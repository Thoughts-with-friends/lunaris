//! Driving the first console once per repaint.
//!
//! # One repaint of [`MelonEgui::advance`]
//!
//! ```text
//!  1. poll_background   finished LAN / Remote Desktop connections, file dialogs
//!  2. (client only)     show the host's picture, send our input → return
//!  3. poll pads         gamepad state, speed-button clicks
//!  4. sample_input      keyboard + pad keys, stylus
//!  5. drive_console     hand pace and input to the console's thread
//!  6. apply_core_settings  renderer, screen mask, cheats — only on a change
//!  7. frames            software: what the console's thread ran (thread_frames)
//!                       OpenGL / --shot: run them here (frames_due, run_frames)
//!  8. after_frames      other consoles' notes, audio, picture upload
//!  9. bookkeeping       FPS readout (1 s window), save flush (1 s)
//! ```
//!
//! Who runs the frames is decided in `console.rs`. The pacing itself is two
//! pure functions at the bottom ([`earn_frames`], [`catch_up_limit`]) shared
//! by both, so it can be tested without a console.

use super::*;

impl MelonEgui {
    /// Run however many emulated frames wall-clock time has earned, then upload
    /// the resulting picture. Called once per repaint from `update`.
    pub(crate) fn advance(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let elapsed = self.last_tick.elapsed();
        self.last_tick = Instant::now();
        // Before the early returns: a dialog may be what produces a cart.
        self.poll_background();

        if self.mode == Mode::RemoteClient {
            self.service_remote_client(ctx);
            self.report_fps(Duration::from_millis(500));
            return;
        }

        // Pumped even without a cart: gilrs only notices a pad being plugged
        // in while its queue is drained, and the Controls page lists pads
        // anyway. Polled once for both consoles; each takes its own pad.
        self.pads.poll();
        self.ensure_audio();
        let pad = self.pad_sample();
        for _ in 0..pad.speed_clicks {
            self.cycle_speed();
        }
        if self.emu.is_none() {
            return;
        }

        // melonDS's "pause when unfocused": state kept, frames not advanced.
        // Either console's window having the focus counts.
        let focused = ctx.input(|i| i.focused)
            || self
                .instances
                .iter()
                .any(|it| it.guest.is_some() && ctx.input_for(it.viewport(), |i| i.focused));
        let unfocused = self.pause_when_unfocused && !focused;
        let (keys, touch) = self.sample_input(ctx, pad.keys);
        // Handed down before the renderer is applied: switching to OpenGL
        // takes the frames back to this thread first (see `console.rs`).
        let threaded = self.threaded();
        self.drive_console(threaded, unfocused, keys, touch);
        self.apply_core_settings();

        // The other consoles run on threads of their own, with only local guests
        // following this one's frame count. Their input is
        // handed to them while their windows are drawn (`guest_view`).
        for guest in self.guests() {
            guest.set_paused(self.paused || unfocused);
        }
        if let Some(console) = &self.emu {
            let followers = self.guests().filter_map(crate::guest::Guest::follower).collect();
            console.set_followers(followers);
        }

        let (ran, stopped) = if threaded {
            self.thread_frames()
        } else {
            let due = self.frames_due(elapsed, unfocused);
            self.run_frames(due, keys, touch)
        };
        self.after_frames(ctx, frame, threaded, ran, stopped);
        self.report_fps(Duration::from_secs(1));
        self.flush_saves_periodically();
    }

    /// Collect whatever finished off the UI thread since the last repaint.
    fn poll_background(&mut self) {
        self.poll_lan();
        self.poll_remote();
        self.poll_dialog();
    }

    /// How many frames to run this repaint.
    ///
    /// * paused / unfocused — none, except one owed by Frame step;
    /// * `--shot` pending — a burst that stops exactly on the target frame;
    /// * framerate limiter off — a fixed burst;
    /// * otherwise — what the elapsed time earned at the DS rate × speed (or
    ///   at the rate a LAN link can sustain), minus audio-sync throttling.
    fn frames_due(&mut self, elapsed: Duration, unfocused: bool) -> u32 {
        let speed = self.effective_speed();
        let due = if self.paused || unfocused {
            // Time spent paused is not owed.
            self.frame_debt = 0.0;
            u32::from(std::mem::take(&mut self.step_pending))
        } else if let Some((at, _)) = &self.shot {
            UNLIMITED_BURST.min(at.saturating_sub(self.frames_run) as u32)
        } else if !self.limit_framerate {
            UNLIMITED_BURST
        } else {
            let rate = FRAME_RATE * f64::from(speed);
            earn_frames(&mut self.frame_debt, elapsed.as_secs_f64(), rate, catch_up_limit(speed))
        };

        // Audio sync: a ring more than 3/4 full means the sound card is behind,
        // so this repaint runs nothing. Only at real time with the limiter on —
        // any other speed outruns the card on purpose.
        let audio_sync = self.audio_sync
            && self.limit_framerate
            && !self.paused
            && crate::speed::is_real_time(speed);
        match &self.audio {
            Ok(audio) if audio_sync && audio.fill() > 0.75 => 0,
            _ => due,
        }
    }

    /// Whether the first console's own thread runs its frames: not under
    /// OpenGL, whose context belongs to this thread, and not for `--shot`,
    /// which has to stop on an exact frame.
    pub(crate) fn threaded(&self) -> bool {
        self.shot.is_none()
            && (!self.video.renderer.is_gl() || self.emu.as_ref().is_some_and(Console::on_thread))
    }

    /// An OpenGL context for a new first console's thread, sharing eframe's,
    /// so the OpenGL renderers run there too. Not for `--shot`, whose frames
    /// run here.
    pub(crate) fn console_gl(&self) -> Option<crate::gl_share::ThreadContext> {
        if self.shot.is_some() || !self.gl_available() {
            return None;
        }
        self.gl_share.as_ref()?.context()
    }

    /// Tell the console's thread what this repaint decided: who runs the
    /// frames, at what pace, with which input.
    fn drive_console(
        &mut self,
        threaded: bool,
        unfocused: bool,
        keys: u32,
        touch: Option<(u16, u16)>,
    ) {
        let control = Control {
            threaded,
            running: !self.paused && !unfocused,
            speed: self.effective_speed(),
            limit: self.limit_framerate,
            audio_sync: self.audio_sync,
            keys,
            touch,
            mic_level: self.mic_level,
        };
        let fill = self.audio.as_ref().map_or(0.0, crate::audio::Audio::fill);
        let Some(console) = &self.emu else { return };
        console.set_control(control);
        console.set_fill(fill);
        if threaded && std::mem::take(&mut self.step_pending) {
            console.step();
        }
    }

    /// What the console's thread ran since the last repaint, reported as
    /// [`Self::run_frames`] reports its own.
    fn thread_frames(&mut self) -> (u32, bool) {
        let Some(console) = self.emu.as_mut() else { return (0, false) };
        let ran = console.take_frames();
        let stop = console.take_stop();
        self.collect_guest_notes();
        let stopped = stop.is_some();
        if let Some(note) = stop {
            self.report_stop(&note);
        }
        (ran, stopped)
    }

    /// Say that the first console stopped, and write a crash report.
    fn report_stop(&mut self, note: &str) {
        self.post_error(self.i18n().f(K::ConsoleNote, &[&note]));
        self.write_crash_report("console 0", note);
    }

    /// This repaint's buttons and stylus for the first console.
    ///
    /// While the Input dialog waits for a key, the press becomes a binding
    /// (`poll_rebind`) and the console sees no buttons at all.
    fn sample_input(&mut self, ctx: &egui::Context, pad_keys: u32) -> (u32, Option<(u16, u16)>) {
        self.poll_rebind(ctx);
        (self.held_keys(ctx, pad_keys), self.sample_touch(ctx))
    }

    /// This console's controller, if it has one and it is switched on.
    pub(crate) fn pad_sample(&self) -> crate::pad::PadSample {
        if self.pad_enabled {
            self.pads.sample(&self.pad_choice, self.active_instance, &self.bindings)
        } else {
            crate::pad::PadSample::default()
        }
    }

    /// The keyboard's DS key mask merged with the pad's, or 0 while
    /// rebinding. Either is left out while switched off in Controls, and the
    /// keyboard while [`Self::keyboard_held_by_ui`].
    pub(crate) fn held_keys(&self, ctx: &egui::Context, pad_keys: u32) -> u32 {
        if self.listening.is_some() {
            return 0;
        }
        let keyboard = self.keyboard_enabled && !self.keyboard_held_by_ui();
        let keys = if keyboard { ctx.input(|i| self.bindings.key_mask(i)) } else { 0 };
        let pad = if self.pad_enabled { pad_keys } else { 0 };
        keys | pad
    }

    /// Push every setting the core holds a copy of, each only when it changed.
    fn apply_core_settings(&mut self) {
        self.apply_render_settings();
        self.apply_renderer();
        self.apply_cheats();
        self.apply_jit();
    }

    /// Turn the JIT on or off as the Emu settings pane says, on a change only:
    /// turning it on starts an empty block cache.
    fn apply_jit(&mut self) {
        let wanted = (self.jit, self.jit_fast_memory);
        if self.applied_jit == Some(wanted) {
            return;
        }
        if self.with_emu(|emu| emu.nds.set_jit_with(wanted.0, wanted.1)).is_some() {
            self.applied_jit = Some(wanted);
        }
    }

    /// Run `due` frames on the first console with this input.
    ///
    /// Returns how many ran and whether the console stopped (in which case the
    /// stop is reported and a crash report written).
    fn run_frames(&mut self, due: u32, keys: u32, touch: Option<(u16, u16)>) -> (u32, bool) {
        let mic_level = self.mic_level;
        let Some((ran, stop_note)) = self.with_emu(|emu| {
            emu.set_input(keys, touch);
            emu.nds.set_mic_level(mic_level);
            let mut ran = 0;
            for _ in 0..due {
                if let Err(note) = emu.run_frame_checked() {
                    return (ran, Some(note));
                }
                ran += 1;
            }
            (ran, None)
        }) else {
            return (0, false);
        };
        if let Some(console) = &self.emu {
            console.publish_frame();
        }

        self.collect_guest_notes();
        let stopped = stop_note.is_some();
        if let Some(note) = stop_note {
            self.report_stop(&note);
        }
        (ran, stopped)
    }

    /// Report what the other consoles' threads said, and close each once it
    /// has stopped for good.
    fn collect_guest_notes(&mut self) {
        let ids: Vec<u32> = self.instances.iter().map(|it| it.id).collect();
        for id in ids {
            self.collect_notes_of(id);
        }
    }

    fn collect_notes_of(&mut self, id: u32) {
        let streamed = self.remote_host.is_some();
        let Some(instance) = self.instance_mut(id) else { return };
        let Some(guest) = instance.guest.as_mut() else { return };
        let opened = guest.output.lock().ok().and_then(|mut out| out.opened.take());
        if let Some(rom) = opened {
            guest.rom.clone_from(&rom);
            // A new cart is a new core, booted with the defaults.
            instance.tuned = None;
            if !streamed {
                instance.settings.push_recent(&rom);
                instance.settings.save_for(id);
                self.load_instance_cheats(id, &rom);
            }
        }
        let Some(guest) = self.guest_of(id) else { return };
        let finished = guest.finished();
        if let Some(note) = guest.take_note() {
            let said = self.i18n().f(K::InstanceNote, &[&id, &note.render(self.i18n())]);
            self.post_warn(said);
            if finished {
                // The report is a diagnostic file, kept in English.
                self.write_crash_report(&format!("instance {id}"), &note.english());
            }
        }
        if finished {
            self.close_guest(id);
        }
    }

    /// Audio, counters and the picture, once a batch of frames has run.
    fn after_frames(
        &mut self,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        threaded: bool,
        ran: u32,
        stopped: bool,
    ) {
        if threaded {
            self.play_thread_audio();
        } else if ran > 0 {
            self.drain_audio();
        }
        self.fps_frames += ran;
        self.frames_run += u64::from(ran);
        if stopped {
            self.paused = true;
            self.post_error(self.i18n().s(K::CoreStopped));
        }
        if ran > 0 {
            self.upload(ctx, frame);
        }
    }

    /// Write pending backup memory once a second, for both consoles, so a
    /// window killed by the task manager loses at most a second of saving.
    fn flush_saves_periodically(&mut self) {
        if self.last_save_flush.elapsed() < SAVE_FLUSH_INTERVAL {
            return;
        }
        self.last_save_flush = Instant::now();
        self.with_emu(|emu| emu.flush_save());
        for guest in self.guests() {
            guest.send(crate::guest::Command::FlushSave);
        }
    }

    /// Recompute the FPS readout once `window` has passed. A Remote Desktop
    /// client counts *received* frames the same way.
    pub(crate) fn report_fps(&mut self, window: Duration) {
        let elapsed = self.fps_since.elapsed();
        if elapsed >= window {
            self.fps = f64::from(self.fps_frames) / elapsed.as_secs_f64();
            self.fps_frames = 0;
            self.fps_since = Instant::now();
        }
    }

    /// Push the Video settings' renderer choice into the core, on a change only
    /// (a renderer swap reallocates every render target).
    ///
    /// melonDS falls back to software when the asked-for renderer cannot start;
    /// that is reported and the setting corrected to what actually happened.
    pub(crate) fn apply_renderer(&mut self) {
        use crate::video::Renderer;

        // OpenGL without a working blitter would draw into a texture nothing
        // can show.
        if self.video.renderer.is_gl() && !self.gl_available() {
            self.video.renderer = Renderer::Software;
        }
        let wanted = self.video.to_core();
        if self.applied_renderer == Some(wanted) {
            return;
        }
        let Some(installed) = self.with_emu(|emu| {
            let installed = Renderer::from_core(emu.nds.set_render_settings(wanted));
            // The compute renderer builds its shaders on demand; without this
            // the first frames come out empty. Bounded, so a driver that never
            // reports done cannot hang the window.
            let mut compiled = 0;
            while emu.nds.gl_shader_compile_step().is_some() && compiled < SHADER_COMPILE_LIMIT {
                compiled += 1;
            }
            installed
        }) else {
            return;
        };

        self.applied_renderer = Some(wanted);
        if installed.is_gl() {
            // The CPU textures stop being refreshed under OpenGL.
            self.textures = None;
        }
        let tr = self.i18n();
        if installed == self.video.renderer {
            self.post(match installed {
                Renderer::Software if self.video.threaded_software => {
                    tr.s(K::RendererNowSoftwareThreaded)
                }
                Renderer::Software => tr.s(K::RendererNowSoftware),
                _ => tr.f(K::RendererNowGl, &[&installed.label(tr), &self.video.scale()]),
            });
        } else {
            self.post_warn(
                tr.f(K::RendererFellBack, &[&self.video.renderer.label(tr), &installed.label(tr)]),
            );
            self.video.renderer = installed;
            self.applied_renderer = Some(self.video.to_core());
        }
    }

    /// Push "Render frames" and the displayed-screens mask, on a change only.
    ///
    /// The mask follows the *explicit* single-screen sizings only: under
    /// `Auto`, hiding a screen would stop it being drawn, and the stale screen
    /// would then be read as idle — a feedback loop.
    pub(crate) fn apply_render_settings(&mut self) {
        let (top, bottom) = match self.view.sizing {
            ScreenSizing::TopOnly => (!self.view.swap, self.view.swap),
            ScreenSizing::BottomOnly => (self.view.swap, !self.view.swap),
            _ => (true, true),
        };
        let wanted = (self.video.render, self.video.displayed_mask(top, bottom));
        if self.applied_render == Some(wanted) {
            return;
        }
        let applied = self.with_emu(|emu| {
            emu.nds.set_render(wanted.0);
            emu.nds.set_displayed_screens(wanted.1);
        });
        if applied.is_some() {
            self.applied_render = Some(wanted);
        }
    }

    /// Move whatever the SPU produced into the output ring.
    pub(crate) fn drain_audio(&mut self) {
        let (Ok(audio), Some(console)) = (&mut self.audio, &self.emu) else {
            return;
        };
        let samples = console.lock().drain_audio(usize::MAX);
        if !samples.is_empty() {
            audio.push(&samples);
        }
    }

    /// Play what the console's thread drained since the last repaint.
    fn play_thread_audio(&mut self) {
        let (Ok(audio), Some(console)) = (&mut self.audio, &self.emu) else {
            return;
        };
        let samples = console.take_audio();
        if !samples.is_empty() {
            audio.push(&samples);
        }
    }

    /// The speed actually used: the setting, except real time whenever a
    /// second console or a LAN peer has to agree with this one about time.
    #[must_use]
    pub fn effective_speed(&self) -> f32 {
        if self.speed_locked() { crate::speed::DEFAULT } else { crate::speed::clamp(self.speed) }
    }

    /// Whether the speed is held at real time (so the UI can say why).
    #[must_use]
    pub fn speed_locked(&self) -> bool {
        self.lan.is_some() || self.has_guest()
    }

    /// Step to the next speed (the pad's left-stick click) and announce it.
    pub fn cycle_speed(&mut self) {
        self.speed = crate::speed::next(self.speed);
        // Debt earned at the old rate would lurch at the new one.
        self.frame_debt = 0.0;
        if self.speed_locked() {
            self.post_warn(self.i18n().f(K::SpeedLocked, &[&crate::speed::label(self.speed)]));
        } else {
            self.post(self.i18n().f(K::SpeedNow, &[&crate::speed::label(self.speed)]));
        }
    }

    /// Set the speed from the UI, clamped to the offered range.
    pub fn set_speed(&mut self, speed: f32) {
        self.speed = crate::speed::clamp(speed);
        self.frame_debt = 0.0;
    }
}

/// How many frames `elapsed` seconds at `rate` frames a second have earned, up
/// to `cap`, carrying the fraction in `debt`.
///
/// What is still owed past `cap` is dropped, so a stall (a dragged window, a
/// debugger) never turns into a burst later.
pub(crate) fn earn_frames(debt: &mut f64, elapsed: f64, rate: f64, cap: u32) -> u32 {
    *debt += elapsed * rate;
    let due = (*debt as u32).min(cap);
    *debt -= f64::from(due);
    if *debt > f64::from(cap) {
        *debt = 0.0;
    }
    due
}

/// The most frames one repaint may run at `speed`: [`MAX_CATCH_UP`] times the
/// speed rounded up, so 4x is not capped below 4x.
pub(crate) fn catch_up_limit(speed: f32) -> u32 {
    let scale = speed.ceil().max(1.0) as u32;
    MAX_CATCH_UP.saturating_mul(scale)
}

#[cfg(test)]
mod tests {
    use super::{FRAME_RATE, MAX_CATCH_UP, catch_up_limit, earn_frames};

    /// One second of 60 Hz repaints at `speed`: how many frames come out.
    fn frames_in_one_second(speed: f32) -> u32 {
        let mut debt = 0.0;
        let cap = catch_up_limit(speed);
        let rate = FRAME_RATE * f64::from(speed);
        (0..60).map(|_| earn_frames(&mut debt, 1.0 / 60.0, rate, cap)).sum()
    }

    #[test]
    fn one_second_of_repaints_earns_the_speed_it_was_asked_for() {
        assert!((59..=60).contains(&frames_in_one_second(1.0)), "{}", frames_in_one_second(1.0));
        assert!((29..=30).contains(&frames_in_one_second(0.5)), "{}", frames_in_one_second(0.5));
        assert!((119..=120).contains(&frames_in_one_second(2.0)), "{}", frames_in_one_second(2.0));
        assert!((239..=240).contains(&frames_in_one_second(4.0)), "{}", frames_in_one_second(4.0));
    }

    #[test]
    fn a_stall_is_dropped_rather_than_paid_back_as_a_burst() {
        let mut debt = 0.0;
        let due = earn_frames(&mut debt, 10.0, FRAME_RATE, MAX_CATCH_UP);
        assert_eq!(due, MAX_CATCH_UP);
        assert_eq!(debt, 0.0, "the surplus is dropped, not carried");
    }

    #[test]
    fn the_catch_up_budget_grows_with_the_speed() {
        assert_eq!(catch_up_limit(1.0), MAX_CATCH_UP);
        assert_eq!(catch_up_limit(0.5), MAX_CATCH_UP, "a slow speed keeps the real-time budget");
        assert_eq!(catch_up_limit(2.0), MAX_CATCH_UP * 2);
        assert_eq!(catch_up_limit(4.0), MAX_CATCH_UP * 4);
        assert!(catch_up_limit(1.5) > MAX_CATCH_UP);
    }
}
