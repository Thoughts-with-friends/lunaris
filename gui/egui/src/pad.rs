//! Game controller input.
//!
//! egui reports keyboard and pointer only, so pads are read straight from the
//! host through [`gilrs`] — XInput on Windows, evdev on Linux, IOKit on macOS,
//! all behind one API, with SDL's controller-mapping database vendored so that
//! a pad's buttons land where their labels say.
//!
//! # What it maps to
//!
//! Whatever [`crate::bindings`] says, which starts as melonDS's own map (and the
//! left stick as the D-pad) and is editable in `Settings ▸ Controls`.
//!
//! # Which pad drives which console
//!
//! Each instance picks one ([`PadChoice`]): none, a pad by name, or "auto" —
//! the Nth connected pad for instance N, so two pads drive two consoles with no
//! setup. A pad plugged in after startup is seen on the next poll; one the
//! platform missed is picked up by [`Pads::redetect`].
//!
//! Input is *merged* with the keyboard rather than replacing it: a key and a
//! button held together are one press.
//!
//! # Latency
//!
//! A pad is read once per repaint, which is as often as the console is
//! advanced -- but reading *state* alone is not enough at that rate. A press
//! that begins and ends between two repaints leaves no trace in the state, so
//! it never reaches the cart at all: at 60 Hz that is any tap shorter than
//! ~17 ms, which is exactly the sort of input a rhythm game or a menu wants.
//!
//! So [`Pads::poll`] latches the presses out of the event queue it is draining
//! anyway, and merges them with the held state. A press is then seen on the
//! very first frame after it happened whatever its length, and a button that
//! was down for one microsecond still counts for one emulated frame.

use crate::bindings::{Bindings, PAD_BUTTONS, Part, STICK_DIRECTIONS};

/// The pad button that steps the emulation speed: the left stick's click.
///
/// Not part of [`crate::bindings`] and not a DS button, so it is free unless
/// the user has deliberately bound it -- [`Pads::sample`] checks, and leaves it
/// alone when they have.
pub const SPEED_BUTTON: gilrs::Button = gilrs::Button::LeftThumb;

/// Which pad an instance reads.
#[derive(Clone, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PadChoice {
    /// No pad: the keyboard only.
    None,
    /// The Nth connected pad for instance N.
    #[default]
    Auto,
    /// The pad with this label, as [`Pads::connected`] lists it.
    Named(String),
}

/// One repaint's worth of controller input for one instance.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct PadSample {
    /// The DS key mask the pad is holding, plus anything pressed and released
    /// since the last poll (active-high, see [`melon_core_api::keys`]).
    pub keys: u32,
    /// How many times [`SPEED_BUTTON`] was clicked since the last poll.
    ///
    /// A count rather than a flag, and taken from the event queue rather than
    /// from the button's state: two clicks inside one repaint are two steps,
    /// and a button *held* is one step rather than sixty a second.
    pub speed_clicks: u32,
}

/// A connected pad, as the last poll saw it.
struct Pad {
    id: gilrs::GamepadId,
    /// Its name, with `#2`, `#3`... after it when several share one.
    label: String,
    /// Buttons pressed since the previous poll, held or not.
    pressed: Vec<gilrs::Button>,
}

/// The host's game controllers, polled once per repaint.
pub struct Pads {
    /// `None` when the platform has no controller support at all, which is not
    /// an error worth stopping for — it just means no pad can be used.
    gilrs: Option<gilrs::Gilrs>,
    /// Why there is no `gilrs`, for the Controls pane.
    error: Option<String>,
    pads: Vec<Pad>,
}

impl Pads {
    /// Open the controller subsystem. Failure here (no permission, no back end)
    /// leaves a [`Pads`] that reports no pads rather than none at all.
    pub fn new() -> Self {
        let mut pads = Self { gilrs: None, error: None, pads: Vec::new() };
        pads.redetect();
        pads
    }

    /// Start the controller subsystem over, so that a pad it missed (or one
    /// that changed driver) is found.
    pub fn redetect(&mut self) {
        // Dropped first: two live instances of some back ends fight over the
        // devices.
        self.gilrs = None;
        match gilrs::Gilrs::new() {
            Ok(gilrs) => (self.gilrs, self.error) = (Some(gilrs), None),
            Err(e) => {
                log::warn!("no controller support ({e}); keyboard only");
                self.error = Some(e.to_string());
            }
        }
        self.pads.clear();
        self.poll();
    }

    /// Why no pad can be used at all, if that is the case.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Drain the event queue, noting which buttons each pad pressed since the
    /// last poll, and list the pads connected now.
    ///
    /// The queue is drained *for* its payload rather than merely to keep gilrs
    /// updating: a `ButtonPressed` is the only record of a press too short to
    /// still be held when this runs, and dropping those is what made a quick
    /// tap feel like a missed one. See the module's Latency note.
    pub fn poll(&mut self) {
        let Some(gilrs) = &mut self.gilrs else {
            self.pads.clear();
            return;
        };
        let mut pressed: Vec<(gilrs::GamepadId, gilrs::Button)> = Vec::new();
        while let Some(event) = gilrs.next_event() {
            if let gilrs::EventType::ButtonPressed(button, _) = event.event {
                pressed.push((event.id, button));
            }
        }

        let mut pads: Vec<Pad> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for (id, pad) in gilrs.gamepads() {
            let name = pad.name().to_owned();
            let same = names.iter().filter(|seen| **seen == name).count();
            names.push(name.clone());
            let label =
                if same == 0 { name } else { format!("{name} #{}", same.saturating_add(1)) };
            let pressed = pressed.iter().filter(|(of, _)| *of == id).map(|(_, b)| *b).collect();
            pads.push(Pad { id, label, pressed });
        }
        self.pads = pads;
    }

    /// The pad `choice` names for `instance`, if it is connected.
    fn chosen(&self, choice: &PadChoice, instance: u32) -> Option<&Pad> {
        match choice {
            PadChoice::None => None,
            PadChoice::Auto => {
                self.pads.get(usize::try_from(instance.saturating_sub(1)).unwrap_or(usize::MAX))
            }
            PadChoice::Named(label) => self.pads.iter().find(|pad| pad.label == *label),
        }
    }

    /// What `instance`'s pad is holding, through its `bindings`.
    #[must_use]
    pub fn sample(&self, choice: &PadChoice, instance: u32, bindings: &Bindings) -> PadSample {
        let (Some(gilrs), Some(pad)) = (&self.gilrs, self.chosen(choice, instance)) else {
            return PadSample::default();
        };
        // Whether the speed button is doing its own job or the user's: a
        // binding wins over the built-in use.
        let speed_button_free = !bindings.is_bound(SPEED_BUTTON);
        let keys = gilrs
            .connected_gamepad(pad.id)
            .map_or(0, |state| bindings.pad_mask(&state, &pad.pressed));
        let clicks = pad.pressed.iter().filter(|b| **b == SPEED_BUTTON).count();
        let speed_clicks =
            if speed_button_free { u32::try_from(clicks).unwrap_or(u32::MAX) } else { 0 };
        PadSample { keys, speed_clicks }
    }

    /// The buttons and stick directions the first pad holding anything holds,
    /// for the Controls page to bind as a chord.
    ///
    /// Buttons pressed since the last poll count too, so that the dialog
    /// cannot miss a press that landed between two repaints — the same reason
    /// [`Self::poll`] latches.
    #[must_use]
    pub fn held_parts(&self) -> Vec<Part> {
        let Some(gilrs) = &self.gilrs else { return Vec::new() };
        self.pads
            .iter()
            .filter_map(|it| gilrs.connected_gamepad(it.id).map(|pad| (it, pad)))
            .map(|(it, pad)| {
                let buttons = PAD_BUTTONS
                    .iter()
                    .filter(|(b, _)| pad.is_pressed(*b) || it.pressed.contains(b))
                    .map(|(b, _)| Part::Button(*b));
                let sticks = STICK_DIRECTIONS
                    .iter()
                    .filter(|(d, _)| d.held(&pad))
                    .map(|(d, _)| Part::Stick(*d));
                buttons.chain(sticks).collect::<Vec<_>>()
            })
            .find(|held| !held.is_empty())
            .unwrap_or_default()
    }

    /// The labels of the pads the last [`Self::poll`] saw, in connection
    /// order (which is what [`PadChoice::Auto`] counts in).
    pub fn connected(&self) -> impl Iterator<Item = &str> {
        self.pads.iter().map(|pad| pad.label.as_str())
    }

    /// The label of the pad `choice` resolves to for `instance`, if any.
    #[must_use]
    pub fn resolved(&self, choice: &PadChoice, instance: u32) -> Option<&str> {
        self.chosen(choice, instance).map(|pad| pad.label.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::PadChoice;

    #[test]
    fn the_choice_is_stored_readably() {
        let json = serde_json::to_string(&PadChoice::Named("Pad".to_owned())).unwrap_or_default();
        assert_eq!(json, r#"{"named":"Pad"}"#);
        assert_eq!(serde_json::to_string(&PadChoice::Auto).unwrap_or_default(), r#""auto""#);
        assert_eq!(serde_json::from_str::<PadChoice>(r#""none""#).ok(), Some(PadChoice::None));
    }
}
