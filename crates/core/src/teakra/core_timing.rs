//! `core_timing.h`: the clock the core hands to the components that count
//! (the timers, then the audio ports, in the order they register).

use super::Teakra;

/// `CoreTiming::Callbacks::Infinity`
pub const INFINITY: u64 = u64::MAX;

impl Teakra {
    /// `CoreTiming::Tick`
    pub(crate) fn core_timing_tick(&mut self) {
        self.timer[0].tick();
        self.timer[1].tick();
        self.btdmp[0].tick();
        self.btdmp[1].tick();
    }

    /// `CoreTiming::Skip`: skip as many ticks as every component can, up to
    /// `maximum`, and say how many.
    pub(crate) fn core_timing_skip(&mut self, maximum: u64) -> u64 {
        let ticks = maximum
            .min(self.timer[0].get_max_skip())
            .min(self.timer[1].get_max_skip())
            .min(self.btdmp[0].get_max_skip())
            .min(self.btdmp[1].get_max_skip());
        self.timer[0].skip(ticks);
        self.timer[1].skip(ticks);
        self.btdmp[0].skip(ticks);
        self.btdmp[1].skip(ticks);
        ticks
    }
}
