//! Host-memory admission for speculative texture work and reusable upload storage.
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
static PRESSURED: AtomicBool = AtomicBool::new(false);
static SHARED_PRESSURED: AtomicBool = AtomicBool::new(false);
static SHARED_CRITICAL: AtomicBool = AtomicBool::new(false);
static HEADROOM: AtomicU64 = AtomicU64::new(u64::MAX);

fn memory_status() -> Option<MEMORYSTATUSEX> {
    // SAFETY: the API initializes the fields of a correctly sized structure.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status)
}

// The texture sweep may run for seconds inside a single submitted frame.
static NEXT_COMMIT_SAMPLE: AtomicU64 = AtomicU64::new(0);
static AVAILABLE_COMMIT: AtomicU64 = AtomicU64::new(u64::MAX);
static RETRY_UPLOAD_AT: AtomicU64 = AtomicU64::new(0);

/// Growth of shared texture storage (existing arena pieces do not charge this).
/// Account for allocations admitted between two OS samples, including concurrent
/// requests from different translation threads.
struct SharedGrowth {
    refresh_at: u64,
    commit: u64,
    physical: u64,
}

impl SharedGrowth {
    fn admit(&mut self, bytes: u64, required: bool) -> bool {
        let reserve = if required { 256 * MIB } else { GIB };
        if bytes == 0 || bytes > self.commit.min(self.physical).saturating_sub(reserve) {
            return false;
        }
        self.commit -= bytes;
        self.physical -= bytes;
        true
    }
}

static SHARED_GROWTH: Mutex<SharedGrowth> = Mutex::new(SharedGrowth { refresh_at: 0, commit: 0, physical: 0 });
static SHARED_DEFERRED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn shared_texture_policy() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_SHARED_TEXTURE_PRESSURE").is_none_or(|v| v != "0"))
}

pub(crate) fn admit_shared_growth(bytes: u64, required: bool) -> bool {
    if !shared_texture_policy() {
        return true;
    }
    let now = crate::host::coarse_ms();
    if now < RETRY_UPLOAD_AT.load(Ordering::Relaxed) {
        return false;
    }
    let mut growth = SHARED_GROWTH.lock().unwrap_or_else(|e| e.into_inner());
    if now >= growth.refresh_at {
        if let Some(status) = memory_status() {
            growth.commit = status.ullAvailPageFile;
            growth.physical = status.ullAvailPhys;
        }
        growth.refresh_at = now.saturating_add(32);
    }
    growth.admit(bytes, required)
}

pub(crate) fn note_shared_deferred() {
    SHARED_DEFERRED.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn shared_deferred() -> u64 {
    SHARED_DEFERRED.load(Ordering::Relaxed)
}

pub(crate) struct MemorySample {
    pub(crate) physical_free: u64,
    pub(crate) commit_available: u64,
    pub(crate) private_commit: Option<u64>,
    pub(crate) working_set: Option<u64>,
}

/// A slow-path sample for the periodic log, independent of texture admission.
pub(crate) fn memory_sample() -> Option<MemorySample> {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let status = memory_status()?;
    let mut process = PROCESS_MEMORY_COUNTERS_EX::default();
    process.cb = std::mem::size_of_val(&process) as u32;
    // SAFETY: our process; cb is the size of the extended counters whose
    // initial fields have the same layout as PROCESS_MEMORY_COUNTERS.
    let read = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut process).cast(), process.cb) } != 0;
    Some(MemorySample {
        physical_free: status.ullAvailPhys,
        commit_available: status.ullAvailPageFile,
        private_commit: read.then_some(process.PrivateUsage as u64),
        working_set: read.then_some(process.WorkingSetSize as u64),
    })
}

pub(crate) fn allocation_error(error: &windows::core::Error) {
    if error.code() == windows::Win32::Foundation::E_OUTOFMEMORY {
        RETRY_UPLOAD_AT.fetch_max(crate::host::coarse_ms().saturating_add(500), Ordering::Relaxed);
    }
}

thread_local! {
    static STAGING_DEFERRED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn note_staging_deferred() {
    STAGING_DEFERRED.set(true);
}

pub(crate) fn take_staging_deferred() -> bool {
    STAGING_DEFERRED.replace(false)
}

pub(crate) fn upload_refused() -> bool {
    crate::host::coarse_ms() < RETRY_UPLOAD_AT.load(Ordering::Relaxed)
}

fn sample_commit(now: u64) -> u64 {
    let next = NEXT_COMMIT_SAMPLE.load(Ordering::Relaxed);
    if now >= next
        && NEXT_COMMIT_SAMPLE
            .compare_exchange(next, now.saturating_add(32), Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        && let Some(status) = memory_status()
    {
        AVAILABLE_COMMIT.store(status.ullAvailPageFile, Ordering::Relaxed);
    }
    AVAILABLE_COMMIT.load(Ordering::Relaxed)
}

fn has_upload_reserve(commit: u64, bake: bool) -> bool {
    // Keep a protective floor against Rust/game OOM aborts without starving
    // bindless world textures or one-shot ped decoration bakes when steady-state
    // commit headroom sits in the 1-4 GiB range on 32 GiB hosts.
    commit >= if bake { 256 * MIB } else { 512 * MIB }
}

fn has_growth_reserve(commit: u64, bake: bool) -> bool {
    // Growing a fresh 64 MiB upload block for speculative bindless prefetch
    // requires more headroom than reusing slices already committed inside the
    // staging pool.
    commit >= if bake { 256 * MIB } else { 1024 * MIB }
}

/// Leave commit for game allocations and submissions already in flight while
/// still letting bindless textures and one-shot material bakes upload.
pub(crate) fn admit_texture_pass(bake: bool) -> bool {
    let now = crate::host::coarse_ms();
    if now < RETRY_UPLOAD_AT.load(Ordering::Relaxed) {
        return false;
    }
    has_upload_reserve(sample_commit(now), bake)
}

/// Whether the staging allocator may commit a brand-new OS upload buffer
/// (reusing existing free ranges in already-committed pool blocks stays open
/// whenever `admit_texture_pass` is true).
pub(crate) fn allow_staging_growth(bake: bool) -> bool {
    let now = crate::host::coarse_ms();
    if now < RETRY_UPLOAD_AT.load(Ordering::Relaxed) {
        return false;
    }
    has_growth_reserve(sample_commit(now), bake)
}

/// The budgets of a smaller PC: with 32 GiB of RAM or less, or forced with
/// `VICTORY_RESIDENCY_LIMITED=1` (`=0` forces them off). On a 48 GiB PC with
/// a 12 GB RDNA2 card the driver still lost the device as the world streamed
/// in until these were forced on (Belobug fix loop, iterations 17-18).
pub(crate) fn limited_host_ram() -> bool {
    static LIMITED: OnceLock<bool> = OnceLock::new();
    *LIMITED.get_or_init(|| {
        let forced = std::env::var("VICTORY_RESIDENCY_LIMITED").ok();
        let limited = match forced.as_deref() {
            Some("1") => true,
            Some("0") => false,
            _ => memory_status().is_some_and(|s| s.ullTotalPhys <= 32 * GIB),
        };
        if forced.is_some() {
            tracing::info!(limited, "host-memory budgets of a smaller PC (VICTORY_RESIDENCY_LIMITED)");
        }
        limited
    })
}

fn next_pressure(was: bool, physical: u64, commit: u64) -> bool {
    if was {
        physical < 5 * GIB || commit < 6 * GIB
    } else {
        physical <= 3 * GIB || commit <= 4 * GIB
    }
}

/// Called by the once-per-second submission sweep. A failed sample keeps the last good state.
pub(crate) fn refresh(shared: Option<(u64, u64)>) {
    if let Some((budget, used)) = shared
        && crate::toggled!("VICTORY_SHARED_PRESSURE")
    {
        let was = SHARED_PRESSURED.load(Ordering::Relaxed);
        let (pressure, critical) = shared_levels(was, budget, used);
        SHARED_PRESSURED.store(pressure, Ordering::Relaxed);
        SHARED_CRITICAL.store(critical, Ordering::Relaxed);
        if was != pressure {
            tracing::info!(
                shared_budget_mib = budget / MIB,
                shared_use_mib = used / MIB,
                pressure,
                "DXGI non-local memory pressure changed"
            );
        }
    }
    let Some(status) = memory_status() else { return };
    let (physical, commit) = (status.ullAvailPhys, status.ullAvailPageFile);
    HEADROOM.store(physical.min(commit), Ordering::Relaxed);
    let was = PRESSURED.load(Ordering::Relaxed);
    let pressure = next_pressure(was, physical, commit);
    if pressure != was {
        PRESSURED.store(pressure, Ordering::Relaxed);
        if pressure {
            tracing::warn!(
                pid = std::process::id(),
                frame = crate::frame::current(),
                physical_free_mib = physical >> 20,
                available_commit_mib = commit >> 20,
                buffer_mirror_span_mib = crate::shadow::live_span_bytes() >> 20,
                texture_staging_mib = crate::texture::live_staging_bytes() >> 20,
                spare_scratch_mib = crate::host::ALIVE[4].load(Ordering::Relaxed) >> 20,
                game_filled_gpu_texture_mib = crate::resource::KINDS[1].load(Ordering::Relaxed) >> 20,
                "host memory pressure: limiting texture prefetch and idle upload storage"
            );
        } else {
            tracing::info!(physical_free_mib = physical >> 20, available_commit_mib = commit >> 20, "host memory pressure cleared");
        }
    }
}

pub(crate) fn headroom() -> Option<u64> {
    let bytes = HEADROOM.load(Ordering::Relaxed);
    (bytes != u64::MAX).then_some(bytes)
}

// As in Cool Fox 821654f: enter at 85%, exit below 75%, and treat 95% as critical.
fn shared_levels(was: bool, budget: u64, used: u64) -> (bool, bool) {
    if budget == 0 {
        return (false, false);
    }
    let used = u128::from(used) * 100;
    let budget = u128::from(budget);
    (used >= budget * if was { 75 } else { 85 }, used >= budget * 95)
}

pub(crate) fn pressured() -> bool {
    PRESSURED.load(Ordering::Relaxed) || SHARED_PRESSURED.load(Ordering::Relaxed)
}

/// True when OS commit headroom is critically low (< 1.5 GiB) or an allocation
/// just failed with `E_OUTOFMEMORY`, requiring emergency throttling.
pub(crate) fn critical_commit() -> bool {
    let now = crate::host::coarse_ms();
    now < RETRY_UPLOAD_AT.load(Ordering::Relaxed)
        || SHARED_CRITICAL.load(Ordering::Relaxed)
        || sample_commit(now) < 1536 * MIB
}

/// Keep a small hot pool through ordinary pressure. Under a real allocation
/// failure, or with under 512 MiB left, favor returning every unused chunk.
pub(crate) fn scratch_pressure_limit() -> u64 {
    let now = crate::host::coarse_ms();
    if !shared_texture_policy()
        || SHARED_CRITICAL.load(Ordering::Relaxed)
        || now < RETRY_UPLOAD_AT.load(Ordering::Relaxed)
    {
        return 0;
    }
    match sample_commit(now) / MIB {
        0..512 => 0,
        512..1536 => 32 * MIB,
        _ => 64 * MIB,
    }
}

/// A soft per-frame admission limit. A single texture can cross it. The
/// queue retains unserved slots so they can be retried on later frames.
pub(crate) fn prefetch_limit(bytes: u64, pressure: bool, critical: bool, limited: bool, staging: u64) -> u64 {
    if critical {
        bytes.min(16 << 20)
    } else if pressure || (limited && staging >= GIB) {
        bytes.min(64 << 20)
    } else {
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxgi_shared_pressure_uses_hysteresis_and_a_critical_threshold() {
        assert_eq!(shared_levels(false, 100, 84), (false, false));
        assert_eq!(shared_levels(false, 100, 85), (true, false));
        assert_eq!(shared_levels(true, 100, 75), (true, false));
        assert_eq!(shared_levels(true, 100, 74), (false, false));
        assert_eq!(shared_levels(false, 100, 95), (true, true));
        assert_eq!(shared_levels(true, 0, 95), (false, false));
    }

    #[test]
    fn shared_growth_cannot_spend_past_the_physical_reserve() {
        let mut growth = SharedGrowth { refresh_at: 0, commit: 4 * GIB, physical: GIB + 32 * MIB };
        assert!(!growth.admit(64 * MIB, false));
        assert!(growth.admit(32 * MIB, false));
        assert!(!growth.admit(1, false));
        assert!(growth.admit(64 * MIB, true));
    }

    #[test]
    fn shared_growth_accounts_for_admitted_bytes_and_preserves_bakes() {
        let mut growth = SharedGrowth { refresh_at: 0, commit: 1056 * MIB, physical: 2 * GIB };
        assert!(growth.admit(16 * MIB, false));
        assert!(growth.admit(16 * MIB, false));
        assert!(!growth.admit(1, false));
        assert!(!growth.admit(769 * MIB, true));
        assert!(growth.admit(768 * MIB, true));
        assert!(!growth.admit(1, true));
        assert!(!growth.admit(u64::MAX, true));
        assert!(!growth.admit(0, true));
        assert_eq!(growth.commit, 256 * MIB);
    }

    #[test]
    fn bake_and_lookahead_leave_room_for_live_game_allocations() {
        for (commit, bake, lookahead, growth) in [
            (128 * MIB, false, false, false),
            (256 * MIB, true, false, false),
            (512 * MIB, true, true, false),
            (768 * MIB, true, true, false),
            (1024 * MIB, true, true, true),
        ] {
            assert_eq!(has_upload_reserve(commit, true), bake);
            assert_eq!(has_upload_reserve(commit, false), lookahead);
            assert_eq!(has_growth_reserve(commit, false), growth);
        }
    }

    #[test]
    fn either_constraint_enters_pressure_and_both_must_recover() {
        assert!(next_pressure(false, 12 * GIB, 4 * GIB));
        assert!(next_pressure(false, 3 * GIB, 16 * GIB));
        assert!(next_pressure(true, 4 * GIB, 7 * GIB));
        assert!(next_pressure(true, 6 * GIB, 5 * GIB));
        assert!(!next_pressure(true, 5 * GIB, 6 * GIB));
        assert!(!next_pressure(false, 4 * GIB, 5 * GIB));
    }

    #[test]
    fn prefetch_respects_existing_budgets_and_resumes_after_recovery() {
        assert_eq!(prefetch_limit(512 << 20, false, false, true, GIB), 64 << 20);
        assert_eq!(prefetch_limit(512 << 20, false, false, true, GIB - 1), 512 << 20);
        assert_eq!(prefetch_limit(512 << 20, false, false, false, 2 * GIB), 512 << 20);
        assert_eq!(prefetch_limit(0, true, true, false, 0), 0);
        assert_eq!(prefetch_limit(8 << 20, true, true, false, 0), 8 << 20);
        assert_eq!(prefetch_limit(512 << 20, true, false, false, 0), 64 << 20);
        assert_eq!(prefetch_limit(512 << 20, true, true, false, 0), 16 << 20);
        assert_eq!(prefetch_limit(192 << 20, false, false, false, 0), 192 << 20);
    }
}
