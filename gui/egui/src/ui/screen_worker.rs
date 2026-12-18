//! Turning a console's framebuffers into images (and xBRZ-scaling them) on a
//! thread of its own.
//!
//! # Why not on the UI thread
//!
//! xBRZ costs 17–23 ms a frame for the two screens — more than a whole 60 Hz
//! frame. Done on the UI thread for another instance's window, it held every
//! repaint past its vsync, and the first console, which runs on the UI thread,
//! fell to about 30 fps. On a wireless link the second console then has to wait
//! for it, so both crawled and the games showed no signal bars.
//!
//! Not on the console's own thread either, for the same reason: the time would
//! come out of its frames instead.
//!
//! So each instance window has a worker. The newest picture is handed to it
//! ([`ScreenWorker::submit`]), replacing one it has not started on yet, and the
//! UI collects whatever it finished ([`ScreenWorker::take`]). A worker slower
//! than the console drops frames rather than falling behind.

use std::{
    sync::{Arc, Condvar, Mutex},
    thread::JoinHandle,
};

use egui::ColorImage;

use crate::upscale::Method;

/// A picture waiting to be converted: both screens, and how to scale them.
type Job = ([Vec<u32>; 2], Method, u8);

#[derive(Default)]
struct State {
    /// The newest picture not yet started on.
    job: Option<Job>,
    /// The newest picture finished, not yet collected.
    done: Option<[ColorImage; 2]>,
    quit: bool,
}

/// A thread converting one window's screens.
pub(crate) struct ScreenWorker {
    shared: Arc<(Mutex<State>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl ScreenWorker {
    /// Start a worker; `name` names its thread.
    pub(crate) fn spawn(name: String) -> Self {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let thread = {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name(name)
                .spawn(move || work(&shared))
                .inspect_err(|e| log::error!("cannot start a screen worker: {e}"))
                .ok()
        };
        Self { shared, thread }
    }

    /// Hand over the newest picture, replacing any the worker has not started.
    pub(crate) fn submit(&self, screens: [Vec<u32>; 2], method: Method, factor: u8) {
        let (state, wake) = &*self.shared;
        if let Ok(mut state) = state.lock() {
            state.job = Some((screens, method, factor));
            wake.notify_one();
        }
    }

    /// The newest finished picture, once.
    pub(crate) fn take(&self) -> Option<[ColorImage; 2]> {
        self.shared.0.lock().ok()?.done.take()
    }
}

impl Drop for ScreenWorker {
    fn drop(&mut self) {
        let (state, wake) = &*self.shared;
        if let Ok(mut state) = state.lock() {
            state.quit = true;
            wake.notify_one();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The thread body: wait for a picture, convert it outside the lock, publish.
fn work(shared: &(Mutex<State>, Condvar)) {
    let (state, wake) = shared;
    loop {
        let job = {
            let Ok(mut guard) = state.lock() else { return };
            loop {
                if guard.quit {
                    return;
                }
                if let Some(job) = guard.job.take() {
                    break job;
                }
                guard = match wake.wait(guard) {
                    Ok(guard) => guard,
                    Err(_) => return,
                };
            }
        };
        let ([top, bottom], method, factor) = job;
        let images = [
            crate::ui::layout::to_image(&top, method, factor),
            crate::ui::layout::to_image(&bottom, method, factor),
        ];
        let Ok(mut guard) = state.lock() else { return };
        guard.done = Some(images);
    }
}

#[cfg(test)]
mod tests {
    use super::ScreenWorker;
    use crate::upscale::Method;

    /// What goes in comes out converted, at the asked-for scale.
    #[test]
    fn a_picture_comes_back_scaled() {
        let worker = ScreenWorker::spawn("test-screens".to_owned());
        let screen = vec![0x00FF_0000; 256 * 192];
        worker.submit([screen.clone(), screen], Method::Xbrz, 2);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let images = loop {
            if let Some(images) = worker.take() {
                break images;
            }
            assert!(std::time::Instant::now() < deadline, "the worker never finished");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(images[0].resolution(), [512, 384]);
        assert_eq!(images[1].pixels()[0], egui::Color32::from_rgb(0xFF, 0, 0));
        assert!(worker.take().is_none(), "taken once");
    }
}
