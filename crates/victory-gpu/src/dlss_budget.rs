//! Texture budget feedback from DLSS Super Resolution. DXGI usage and budget
//! stay untouched in the diagnostics.
//!
//! The stepped response and gradual restoration follow Foxhound commits
//! 8ac3d29 and 6634381. Retirements need time to reach DXGI, so reductions
//! are separated in wall time as well as by a run of failed evaluations.

const MIB: u64 = 1 << 20;
const STEP: u64 = 512 * MIB;
const MAX_REDUCTION: u64 = 4 * STEP;
const FAILED_RUN: u32 = 12;
const RESTORE_RUN: u32 = 1_800;
const RETIREMENT_MS: u64 = 3_000;

#[derive(Clone, Copy)]
pub(crate) enum Evaluation {
    Success,
    OutOfMemory,
    OtherFailure,
}

#[derive(Default)]
struct Recovery {
    failures: u32,
    successes: u32,
    reduction: u64,
    last_step: Option<u64>,
    interrupted: bool,
}

#[derive(Default)]
struct Change {
    resumed: bool,
    reduction: Option<u64>,
}

impl Recovery {
    fn observe(&mut self, evaluation: Evaluation, now: u64) -> Change {
        let mut change = Change::default();
        match evaluation {
            Evaluation::OutOfMemory => {
                self.successes = 0;
                self.failures = self.failures.saturating_add(1).min(FAILED_RUN);
                if self.failures == FAILED_RUN {
                    self.interrupted = true;
                    let can_step = self
                        .last_step
                        .is_none_or(|at| now.saturating_sub(at) >= RETIREMENT_MS);
                    if can_step && self.reduction < MAX_REDUCTION {
                        self.reduction += STEP;
                        self.last_step = Some(now);
                        change.reduction = Some(self.reduction);
                    }
                }
            }
            Evaluation::Success => {
                self.failures = 0;
                change.resumed = std::mem::take(&mut self.interrupted);
                if self.reduction != 0 {
                    self.successes += 1;
                    if self.successes >= RESTORE_RUN {
                        self.successes = 0;
                        self.reduction -= STEP;
                        change.reduction = Some(self.reduction);
                    }
                }
            }
            Evaluation::OtherFailure => {
                self.failures = 0;
                self.successes = 0;
            }
        }
        change
    }
}

/// Reserve real VRAM for Streamline. Existing free slices in our texture
/// heaps are already charged to the process and cannot satisfy its allocation.
pub(crate) fn raw_line(
    budget: u64,
    super_resolution: bool,
    framegen: Option<u64>,
    reduction: u64,
) -> Option<u64> {
    let sr = if super_resolution { 768 * MIB } else { 0 };
    let base = sr.max(framegen.unwrap_or(0));
    (base > 0 && budget > 0).then(|| {
        let reserve = (base.min(budget / 4) + reduction).min(budget / 2);
        budget - reserve
    })
}

#[cfg(windows)]
mod live {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    static STATE: Mutex<Recovery> = Mutex::new(Recovery {
        failures: 0,
        successes: 0,
        reduction: 0,
        last_step: None,
        interrupted: false,
    });
    static REDUCTION: AtomicU64 = AtomicU64::new(0);

    pub(crate) fn enabled() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("VICTORY_DLSS_SHED").is_none_or(|value| value != "0"))
    }

    pub(crate) fn observe(evaluation: Evaluation) {
        if !enabled() {
            return;
        }
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let change = state.observe(evaluation, crate::host::coarse_ms());
        if let Some(bytes) = change.reduction {
            REDUCTION.store(bytes, Relaxed);
            tracing::info!(
                extra_reserve_mib = bytes / MIB,
                "DLSS SR changed the texture budget reserve"
            );
        }
        if change.resumed {
            tracing::info!(
                extra_reserve_mib = state.reduction / MIB,
                "DLSS SR evaluated a frame after its VRAM failure streak"
            );
        }
    }

    /// The additional reserve, beyond the launch settings.
    pub(crate) fn reduction() -> u64 {
        REDUCTION.load(Relaxed)
    }
}

#[cfg(windows)]
pub(crate) use live::{enabled, observe, reduction};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_failures_reserve_more_and_retirements_have_time_to_land() {
        let mut state = Recovery::default();
        for _ in 1..FAILED_RUN {
            assert!(
                state
                    .observe(Evaluation::OutOfMemory, 1)
                    .reduction
                    .is_none()
            );
        }
        assert_eq!(
            state.observe(Evaluation::OutOfMemory, 1).reduction,
            Some(STEP)
        );
        for _ in 0..120 {
            assert!(
                state
                    .observe(Evaluation::OutOfMemory, RETIREMENT_MS)
                    .reduction
                    .is_none()
            );
        }
        for step in 2..=4 {
            let at = 1 + RETIREMENT_MS * (step - 1);
            assert_eq!(
                state.observe(Evaluation::OutOfMemory, at).reduction,
                Some(step * STEP)
            );
        }
        assert!(
            state
                .observe(Evaluation::OutOfMemory, 1 + RETIREMENT_MS * 5)
                .reduction
                .is_none()
        );
    }

    #[test]
    fn restored_budget_requires_consecutive_successful_evaluations() {
        let mut state = Recovery {
            reduction: STEP,
            interrupted: true,
            ..Default::default()
        };
        assert!(state.observe(Evaluation::Success, 1).resumed);
        for _ in 2..RESTORE_RUN {
            assert!(state.observe(Evaluation::Success, 2).reduction.is_none());
        }
        state.observe(Evaluation::OtherFailure, 2);
        for _ in 1..RESTORE_RUN {
            let change = state.observe(Evaluation::Success, 3);
            assert!(!change.resumed && change.reduction.is_none());
        }
        assert_eq!(state.observe(Evaluation::Success, 3).reduction, Some(0));
    }

    #[test]
    fn sr_has_raw_headroom_without_frame_generation_and_small_cards_keep_half() {
        let budget = 11_014 * MIB;
        assert_eq!(raw_line(budget, false, None, 0), None);
        assert_eq!(raw_line(budget, true, None, 0), Some((11_014 - 768) * MIB));
        assert_eq!(
            raw_line(budget, true, Some(1280 * MIB), STEP),
            Some((11_014 - 1280 - 512) * MIB)
        );
        assert_eq!(
            raw_line(4 * 1024 * MIB, true, None, MAX_REDUCTION),
            Some(2 * 1024 * MIB)
        );
    }
}
