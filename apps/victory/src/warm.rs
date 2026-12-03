//! `victory warm`: host pipelines made ahead of a run (`known_pipelines`), in
//! processes of their own: a compiler that crashes or hangs costs one pipeline.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use victory_hle::known_pipelines as known;

/// Pipelines a process makes before another takes its place: the compiler's
/// and the translations' memory goes with it.
const AT_ONCE: usize = 40;
/// A pipeline that takes longer is taken for one the compiler hangs on.
const LONGEST: Duration = Duration::from_secs(180);
/// Retry an empty worker start before leaving the remaining work for next time.
const MAX_FAILED_STARTS: u32 = 5;

/// As the runs count one that takes long.
const SLOW_MS: f64 = 1000.0;

fn folder() -> Result<PathBuf> {
    let cfg = victory_core::Config::load()?;
    Ok(cfg.cache_subdir("shaders")?.with_file_name("pipelines"))
}

fn driver_cache_fingerprint(exe: &Path, bytes: impl std::io::Read, host: &str) -> std::io::Result<String> {
    let mut hash = blake3::Hasher::new();
    hash.update(b"foxgraan-driver-pipelines-v1\0");
    hash.update(host.as_bytes());
    hash.update(b"\0");
    hash.update(exe.as_os_str().as_encoded_bytes());
    hash.update(b"\0");
    hash.update_reader(bytes)?;
    Ok(hash.finalize().to_hex()[..32].to_owned())
}

pub fn run(jobs: Option<usize>, limit: Option<usize>, again: bool, used: bool, these: Option<String>) -> Result<()> {
    let dir = folder()?;
    if let Some(these) = these {
        return make(&dir, &these);
    }
    let began = Instant::now();
    victory_hle::known_pipelines::use_translations(dir.with_file_name("shaders"));
    // Driver work from a different executable path or build cannot be
    // assumed to be present. The shader cache and the title's book remain shared.
    let exe = std::env::current_exe()?.canonicalize()?;
    let fingerprint = driver_cache_fingerprint(&exe, std::fs::File::open(&exe)?, &known::fingerprint())?;
    let done_file = dir.join(format!("warm-done-{fingerprint}.txt"));
    let bad_file = dir.join(format!("warm-bad-{fingerprint}.txt"));
    let keys = known::keys(&dir).with_context(|| format!("reading the pipeline journal in {}", dir.display()))?;
    let listed = std::fs::read_to_string(&done_file).unwrap_or_default();
    let done: HashSet<&str> = listed.lines().collect();
    let bad = std::fs::read_to_string(&bad_file).unwrap_or_default();
    let bad: HashSet<&str> = bad.lines().filter_map(|l| l.split(' ').next()).collect();
    let early = std::fs::read_to_string(dir.join("early-pipelines.txt")).unwrap_or_default();
    let early: HashSet<&str> = early.lines().collect();
    // Those earlier runs drew with first, the others in no order (by key).
    let mut all: Vec<usize> = (0..keys.len())
        .filter(|&n| {
            let key = keys[n].as_str();
            (again || !done.contains(key)) && !bad.contains(key) && (!used || early.contains(key))
        })
        .collect();
    all.sort_by_key(|&n| (!early.contains(keys[n].as_str()), &keys[n]));
    all.truncate(limit.unwrap_or(usize::MAX));
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let jobs = jobs.unwrap_or(cores * 2 / 3).max(1);
    println!(
        "{} pipelines known, {} made before ({fingerprint}), {} bad; {} to make, {jobs} processes",
        keys.len(),
        done.len(),
        bad.len(),
        all.len()
    );
    let chunks: Vec<&[usize]> = all.chunks(AT_ONCE).collect();
    let next = AtomicUsize::new(0);
    let incomplete = AtomicBool::new(false);
    let state = Mutex::new((Vec::<f64>::new(), 0usize, 0usize));
    let done_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&done_file)?);
    // (Read back by the runs: these are made beside the others, not before.)
    let slow_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(dir.join("slow-pipelines.txt"))?);
    let bad_out = Mutex::new(std::fs::OpenOptions::new().create(true).append(true).open(&bad_file)?);
    std::thread::scope(|s| {
        for _ in 0..jobs.min(chunks.len()) {
            s.spawn(|| {
                'chunks: while let Some(&chunk) = chunks.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut rest = chunk;
                    let mut failed_starts = 0;
                    while !rest.is_empty() {
                        let (completed, failure) = child(rest, |n, ms, there| {
                            if ms >= SLOW_MS {
                                let _ = writeln!(lock(&slow_out), "\n{} {ms:.0}", keys[n]);
                            }
                            let mut state = lock(&state);
                            state.0.push(ms);
                            state.1 += usize::from(!there);
                            let count = state.0.len();
                            if count.is_multiple_of(1000) {
                                println!("{count} of {}, {:.0} s", all.len(), began.elapsed().as_secs_f64());
                            }
                            drop(state);
                            let _ = writeln!(lock(&done_out), "{}", keys[n]);
                        });
                        rest = &rest[completed..];
                        let Some((active, why)) = failure else { break };
                        if rest.is_empty() {
                            break;
                        }
                        if let Some(position) = active.and_then(|n| rest.iter().position(|&m| m == n)) {
                            let n = rest[position];
                            println!("pipeline {n} {}: {why}", keys[n]);
                            let _ = writeln!(lock(&bad_out), "{} {why}", keys[n]);
                            lock(&state).2 += 1;
                            rest = &rest[position + 1..];
                            failed_starts = 0;
                            continue;
                        }
                        // A worker can stop before starting a pipeline or between two.
                        failed_starts = if completed > 0 { 0 } else { failed_starts + 1 };
                        if failed_starts >= MAX_FAILED_STARTS {
                            println!("pipeline worker stopped after {MAX_FAILED_STARTS} failed starts: {why}");
                            incomplete.store(true, Ordering::Relaxed);
                            break 'chunks;
                        }
                        let delay = Duration::from_secs(1 << failed_starts);
                        println!("pipeline worker ended without an active pipeline: {why}; retrying in {} s", delay.as_secs());
                        std::thread::sleep(delay);
                    }
                }
            });
        }
    });
    let (mut times, refused, crashed) = state.into_inner().unwrap_or_else(|e| e.into_inner());
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times.get((times.len() as f64 * q) as usize).copied().unwrap_or(0.0);
    println!(
        "{} made in {:.0} s ({refused} have no host pipeline, {crashed} ended their process); ms each: median {:.1}, p90 {:.1}, p99 {:.1}, most {:.0}, sum {:.0} s",
        times.len(),
        began.elapsed().as_secs_f64(),
        at(0.5),
        at(0.9),
        at(0.99),
        times.last().copied().unwrap_or(0.0),
        times.iter().sum::<f64>() / 1e3
    );
    anyhow::ensure!(!incomplete.load(Ordering::Relaxed), "pipeline warm-up incomplete after worker startup failures");
    Ok(())
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct WorkerProgress {
    completed: usize,
    active: Option<usize>,
}

impl WorkerProgress {
    fn observe(&mut self, requested: &[usize], line: &str) -> Option<(usize, f64, bool)> {
        let mut words = line.split_whitespace();
        match words.next()? {
            "at" => {
                self.active = words.next().and_then(|n| n.parse().ok());
                None
            }
            "made" => {
                let n = words.next()?.parse().ok()?;
                let ms = words.next()?.parse().ok()?;
                let there = words.next()? == "1";
                if self.active != Some(n) {
                    return None;
                }
                let position = requested[self.completed..].iter().position(|&m| m == n)?;
                self.completed += position + 1;
                self.active = None;
                Some((n, ms, there))
            }
            _ => None,
        }
    }
}

/// Returns the completed prefix and any failure with the pipeline that was active.
fn child(these: &[usize], mut each: impl FnMut(usize, f64, bool)) -> (usize, Option<(Option<usize>, String)>) {
    let list: Vec<String> = these.iter().map(usize::to_string).collect();
    let spawned = std::env::current_exe().and_then(|exe| {
        use std::os::windows::process::CommandExt;
        const IDLE_PRIORITY_CLASS: u32 = 0x40;
        Command::new(exe)
            .args(["warm", "--these", &list.join(",")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(IDLE_PRIORITY_CLASS)
            .spawn()
    });
    let mut process = match spawned {
        Ok(process) => process,
        Err(error) => return (0, Some((None, format!("could not start: {error}")))),
    };
    let Some(out) = process.stdout.take() else {
        let _ = process.kill();
        let _ = process.wait();
        return (0, Some((None, "worker output is unavailable".into())));
    };
    let process = Mutex::new(process);
    let (heard, over) = (Mutex::new(Instant::now()), AtomicBool::new(false));
    let hung = AtomicBool::new(false);
    let mut progress = WorkerProgress::default();
    std::thread::scope(|s| {
        let watchdog = s.spawn(|| {
            loop {
                std::thread::park_timeout(Duration::from_millis(500));
                if over.load(Ordering::Acquire) {
                    return;
                }
                if lock(&heard).elapsed() > LONGEST {
                    hung.store(true, Ordering::Relaxed);
                    let _ = lock(&process).kill();
                    return;
                }
            }
        });
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            *lock(&heard) = Instant::now();
            if let Some((n, ms, there)) = progress.observe(these, &line) {
                each(n, ms, there);
            }
        }
        over.store(true, Ordering::Release);
        watchdog.thread().unpark();
    });
    let status = lock(&process).wait();
    let well = status.as_ref().is_ok_and(|s| s.success());
    if well {
        return (these.len(), None);
    }
    let why = if hung.load(Ordering::Relaxed) {
        format!("hung for {} s", LONGEST.as_secs())
    } else {
        status.map_or_else(|e| e.to_string(), |s| format!("{s}"))
    };
    (progress.completed, Some((progress.active, why)))
}

/// What such a process does.
fn make(dir: &Path, these: &str) -> Result<()> {
    let these: Vec<usize> = these.split(',').map(|n| n.parse().context("--these")).collect::<Result<_>>()?;
    let cfg = victory_core::Config::load()?;
    victory_hle::known_pipelines::use_translations(cfg.cache_subdir("shaders")?);
    let mut out = std::io::stdout();
    known::make(dir, &these, |n, came| {
        let told = match came {
            None => writeln!(out, "at {n}"),
            Some((ms, there)) => writeln!(out, "made {n} {ms:.2} {}", u8::from(there)),
        };
        if told.and_then(|()| out.flush()).is_err() {
            // Whoever asked is gone.
            std::process::exit(1);
        }
    }).with_context(|| format!("reading the shader and pipeline journals in {}", dir.display()))?;
    // Without what a run's end does (nothing to save, the host's threads).
    let _ = out.flush();
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_only_attributes_failure_to_an_unfinished_pipeline() {
        let requested = [18, 4, 27];
        let mut progress = WorkerProgress::default();
        assert_eq!(progress.active, None);
        assert_eq!(progress.observe(&requested, "at 18"), None);
        assert_eq!(progress.active, Some(18));
        assert_eq!(progress.observe(&requested, "made 18 12.40 1"), Some((18, 12.4, true)));
        assert_eq!(progress.completed, 1);
        assert_eq!(progress.active, None);
        assert_eq!(progress.observe(&requested, "made 27 4.00 1"), None);
        assert_eq!(progress.observe(&requested, "at 4"), None);
        assert_eq!(progress.active, Some(4));
    }

    #[test]
    fn warm_marker_changes_with_executable_path_build_and_host() {
        let fingerprint = |path, build: &[u8], host| {
            driver_cache_fingerprint(Path::new(path), build, host).unwrap()
        };
        let first = fingerprint("control/victory.exe", b"build a", "driver a");
        assert_eq!(first, fingerprint("control/victory.exe", b"build a", "driver a"));
        assert_ne!(first, fingerprint("experimental/victory.exe", b"build a", "driver a"));
        assert_ne!(first, fingerprint("control/victory.exe", b"build b", "driver a"));
        assert_ne!(first, fingerprint("control/victory.exe", b"build a", "driver b"));
    }
}
