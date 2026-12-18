//! Time: the DS's frame rate, its real-time clock (RTC), and the fixed RTC a
//! repeatable test run needs.

use super::*;

/// The DS video frame rate, `33_513_982 / 560_190` ≈ 59.826 Hz.
///
/// Slightly under a typical 60 Hz display, so every pacing loop counts frames
/// against a clock rather than running one per repaint. The single definition
/// shared by the UI pacing, the second console, the LAN link and Remote
/// Desktop.
pub const FRAME_RATE: f64 = 33_513_982.0 / 560_190.0;

/// A wall-clock date and time, as the DS's RTC takes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Clock {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}

impl Clock {
    pub(crate) const fn from_parts(parts: (i32, i32, i32, i32, i32, i32)) -> Self {
        let (year, month, day, hour, minute, second) = parts;
        Self { year, month, day, hour, minute, second }
    }
}

/// The current UTC date and time, for the Date and time dialog's "Now" button.
pub fn utc_clock() -> Clock {
    Clock::from_parts(if deterministic_rtc() { FIXED_RTC } else { utc_now() })
}

/// The clock a deterministic run boots with. Arbitrary, but fixed: what matters
/// is that two runs get the same one.
pub(crate) const FIXED_RTC: (i32, i32, i32, i32, i32, i32) = (2026, 1, 1, 12, 0, 0);

/// Whether new consoles get [`FIXED_RTC`] rather than the wall clock.
static DETERMINISTIC_RTC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Boot every console from here on with a fixed clock.
///
/// The RTC is the one input to an otherwise deterministic core that changes
/// between runs, and carts read it during their intros — so with the wall clock
/// two captures of "frame 2600" need not show the same thing. `--selftest` and
/// `--shot` exist to be compared against each other and against melonDS, so
/// they call this; an interactive session wants the real date and does not.
pub fn use_deterministic_rtc() {
    DETERMINISTIC_RTC.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn deterministic_rtc() -> bool {
    DETERMINISTIC_RTC.load(std::sync::atomic::Ordering::Relaxed)
}
