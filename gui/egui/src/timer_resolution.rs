//! A 1 ms system timer for as long as the program runs, as melonDS gets from
//! SDL (`SDL_HINT_TIMER_RESOLUTION`).
//!
//! Windows ends a timed wait on a condition variable or a socket on its timer's
//! tick, 15.6 ms by default, however short the wait asked for. The console
//! thread naps on a condition variable between frames, and a LAN session waits
//! on its socket for the other side; at that tick, two consoles can answer each
//! other a tick late at every turn, which a LAN client feels as its stylus
//! trailing behind. With a 1 ms tick, a 0.5 ms nap lasts about 1.5 ms instead
//! of 15.
//!
//! On other systems timed waits already wake when asked, and this does nothing.

/// Raises the timer resolution while it lives.
pub(crate) struct TimerResolution {
    #[cfg(windows)]
    raised: bool,
}

#[cfg(windows)]
impl TimerResolution {
    pub(crate) fn new() -> Self {
        // SAFETY: no pointers; every successful call is matched by
        // timeEndPeriod in Drop.
        let raised = unsafe { windows_sys::Win32::Media::timeBeginPeriod(1) } == 0;
        if !raised {
            log::warn!("could not raise the timer resolution to 1 ms");
        }
        Self { raised }
    }
}

#[cfg(windows)]
impl Drop for TimerResolution {
    fn drop(&mut self) {
        if self.raised {
            // SAFETY: matches the successful timeBeginPeriod(1) in `new`.
            unsafe { windows_sys::Win32::Media::timeEndPeriod(1) };
        }
    }
}

#[cfg(not(windows))]
impl TimerResolution {
    pub(crate) const fn new() -> Self {
        Self {}
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::{
        sync::{Condvar, Mutex},
        time::{Duration, Instant},
    };

    use super::*;

    #[test]
    fn short_condvar_waits_end_well_inside_a_frame() {
        let _timer = TimerResolution::new();
        let (lock, cvar) = (Mutex::new(()), Condvar::new());
        let start = Instant::now();
        for _ in 0..20 {
            let guard = lock.lock().unwrap();
            let _ = cvar.wait_timeout(guard, Duration::from_micros(500));
        }
        let each = start.elapsed() / 20;
        assert!(each < Duration::from_millis(8), "a 0.5 ms wait took {each:?}");
    }
}
