//! Keeping the queue between the engine (sound card clock) and the sender
//! (system timer clock) from running dry or over: the resampling ratio is
//! nudged a little according to how full the queue is.

/// Largest correction (0.5 %, inaudible).
pub const MAX_ADJUST: f64 = 0.005;

/// Relative resampling ratio for the next chunk. `fill` and `target` in
/// frames. Fuller than the target → consume faster (fewer output frames per
/// input frame → ratio below 1); emptier → slower.
pub fn rate_ratio(fill: f64, target: f64) -> f64 {
    if target <= 0.0 {
        return 1.0;
    }
    let err = (fill - target) / target;
    1.0 - (err * 0.002).clamp(-MAX_ADJUST, MAX_ADJUST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nudges_toward_the_target_and_stays_small() {
        assert_eq!(rate_ratio(1000.0, 1000.0), 1.0);
        assert!(rate_ratio(2000.0, 1000.0) < 1.0, "too full: consume faster");
        assert!(rate_ratio(200.0, 1000.0) > 1.0, "nearly empty: slow down");
        for fill in [0.0, 1.0, 5000.0, 1e9] {
            let r = rate_ratio(fill, 1000.0);
            assert!((r - 1.0).abs() <= MAX_ADJUST + 1e-12, "{fill}: {r}");
        }
        assert_eq!(rate_ratio(5.0, 0.0), 1.0);
    }

    #[test]
    fn a_drifting_clock_is_followed_without_running_dry() {
        // The engine delivers 0.1 % more than the sender takes.
        let target = 11_025.0;
        let mut fill = target;
        let (mut max, mut min) = (0.0f64, f64::MAX);
        for _ in 0..20_000 {
            let r = rate_ratio(fill, target);
            fill += 1000.0 * 1.001 - 1000.0 / r;
            max = max.max(fill);
            min = min.min(fill);
        }
        assert!(min > target * 0.5 && max < target * 1.5, "{min} .. {max}");
    }
}
