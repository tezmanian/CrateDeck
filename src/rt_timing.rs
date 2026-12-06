//! Steady wake-ups for the timing threads (MIDI Clock, Link adapter).
//!
//! Without help the systems let a sleeping thread oversleep by a lot:
//!
//! * **Windows:** `sleep` rounds up to the timer tick of 15.6 ms unless a
//!   program asks for a finer one (`timeBeginPeriod(1)`).
//! * **macOS:** timer coalescing and *App Nap* delay threads without a
//!   suitable policy by many milliseconds. The thread gets a real-time
//!   (time-constraint) policy and the process an activity "user initiated,
//!   latency critical" so App Nap does not apply.
//! * **Linux:** the highest priority the user may have (`thread_priority`);
//!   without the right to it a warning is logged, nothing fails.
//!
//! [`enter`] is called at the start of the thread; the returned guard undoes
//! the process-wide parts (timer resolution, activity) when it is dropped.

/// What [`enter`] switched on; dropping it switches it off again.
pub struct RtGuard {
    #[cfg(windows)]
    timer: bool,
    #[cfg(target_os = "macos")]
    activity: Option<mac::Activity>,
}

/// Prepare the calling thread for precise wake-ups (see the module docs).
pub fn enter(name: &str) -> RtGuard {
    // Priority (Windows: time critical, Linux: as high as allowed, macOS:
    // the real-time policy below replaces it).
    #[cfg(not(target_os = "macos"))]
    if let Err(e) =
        thread_priority::set_current_thread_priority(thread_priority::ThreadPriority::Max)
    {
        tracing::warn!(
            "{name}: keine hohe Thread-Priorität möglich ({e:?}) – das Timing kann unter Last schwanken"
        );
    }
    #[cfg(target_os = "macos")]
    {
        if let Err(code) = mac::time_constraint(1_000_000, 100_000, 500_000) {
            tracing::warn!("{name}: Echtzeit-Richtlinie nicht gesetzt (Mach-Fehler {code})");
        }
    }
    RtGuard {
        #[cfg(windows)]
        timer: win::begin(),
        #[cfg(target_os = "macos")]
        activity: Some(mac::Activity::begin(name)),
    }
}

impl Drop for RtGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.timer {
            win::end();
        }
        #[cfg(target_os = "macos")]
        if let Some(a) = self.activity.take() {
            a.end();
        }
    }
}

#[cfg(windows)]
mod win {
    #[link(name = "winmm")]
    extern "system" {
        fn timeBeginPeriod(period_ms: u32) -> u32;
        fn timeEndPeriod(period_ms: u32) -> u32;
    }

    /// Timer resolution 1 ms for the process (counted: every `begin` needs
    /// its `end`). `true` when it was granted.
    pub fn begin() -> bool {
        // SAFETY: plain system call without pointers.
        unsafe { timeBeginPeriod(1) == 0 }
    }

    pub fn end() {
        // SAFETY: as above; matches a successful `begin`.
        unsafe {
            timeEndPeriod(1);
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, ProtocolObject};
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

    #[repr(C)]
    struct TimebaseInfo {
        numer: u32,
        denom: u32,
    }

    /// `thread_time_constraint_policy_data_t`.
    #[repr(C)]
    struct TimeConstraint {
        period: u32,
        computation: u32,
        constraint: u32,
        preemptible: i32,
    }

    extern "C" {
        fn mach_timebase_info(info: *mut TimebaseInfo) -> i32;
        fn mach_thread_self() -> u32;
        fn thread_policy_set(thread: u32, flavor: u32, policy_info: *mut i32, count: u32) -> i32;
    }

    const THREAD_TIME_CONSTRAINT_POLICY: u32 = 2;

    /// Real-time policy for the calling thread: it wants `computation_ns`
    /// of every `period_ns`, finished within `constraint_ns`.
    pub fn time_constraint(
        period_ns: u64,
        computation_ns: u64,
        constraint_ns: u64,
    ) -> Result<(), i32> {
        let mut tb = TimebaseInfo { numer: 0, denom: 0 };
        // SAFETY: `tb` is a valid out-parameter.
        let r = unsafe { mach_timebase_info(&mut tb) };
        if r != 0 || tb.numer == 0 {
            return Err(r);
        }
        // Nanoseconds → Mach absolute time.
        let abs = |ns: u64| (ns * u64::from(tb.denom) / u64::from(tb.numer)) as u32;
        let mut p = TimeConstraint {
            period: abs(period_ns),
            computation: abs(computation_ns),
            constraint: abs(constraint_ns),
            preemptible: 1,
        };
        let count = (std::mem::size_of::<TimeConstraint>() / std::mem::size_of::<i32>()) as u32;
        // SAFETY: `p` is a valid `thread_time_constraint_policy_data_t` of
        // `count` integers; the thread port is the calling thread's own.
        let r = unsafe {
            thread_policy_set(
                mach_thread_self(),
                THREAD_TIME_CONSTRAINT_POLICY,
                (&mut p as *mut TimeConstraint).cast(),
                count,
            )
        };
        if r == 0 {
            Ok(())
        } else {
            Err(r)
        }
    }

    /// A running `NSProcessInfo` activity (no App Nap, no timer
    /// coalescing); ended on the thread that began it.
    pub struct Activity(Retained<ProtocolObject<dyn NSObjectProtocol>>);

    impl Activity {
        pub fn begin(reason: &str) -> Self {
            let info = NSProcessInfo::processInfo();
            let reason = NSString::from_str(reason);
            let a = info.beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiated | NSActivityOptions::LatencyCritical,
                &reason,
            );
            Self(a)
        }

        pub fn end(self) {
            let info = NSProcessInfo::processInfo();
            // SAFETY: the object came from `beginActivityWithOptions:reason:`.
            unsafe { info.endActivity(&self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn entering_and_leaving_works_on_this_system() {
        // Only that it neither panics nor fails when the rights are missing
        // (CI containers): the effect on timing is measured by hand.
        let g = super::enter("test");
        drop(g);
    }
}
