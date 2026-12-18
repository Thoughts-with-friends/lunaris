//! Which key and which pad button each DS button answers to.
//!
//! # Why this is a setting rather than a constant
//!
//! The defaults are melonDS's own, and most people never touch them. But a
//! keyboard that is not US QWERTY puts `Z` and `X` somewhere else entirely, and
//! a pad whose face buttons are labelled the other way round needs the two
//! swapped — neither of which a fixed table can answer. So the whole map is
//! saved with the rest of the instance's settings and edited in
//! `Settings ▸ Controls`, laid out the way melonDS lays it out.
//!
//! # How it is stored
//!
//! By **name**, not by number: `"X"` and `"East"` rather than the discriminants
//! `egui::Key` and `gilrs::Button` happen to have today. A settings file
//! written by one version has to keep meaning the same thing after either
//! library renumbers its enum, and a person editing the JSON by hand should be
//! able to read it.
//!
//! An unknown name is dropped rather than refused, leaving that button
//! unbound — a file from a newer version must not stop the emulator starting.
//!
//! # Sticks
//!
//! Each DS button may also answer to one direction of either analog stick
//! (`"LeftStickY+"` is the left stick pushed up). Out of the box the left stick
//! is the D-pad and the right stick is free, but both are bound like anything
//! else. A file written before sticks were bindable has no `axis` at all, and
//! reads as those defaults rather than as "unbound", so nobody's stick stops
//! working on upgrade.

use melon_core_api::keys;

/// One of the DS's twelve buttons.
///
/// The touchscreen is deliberately absent: it is not a button, and it is
/// already bound to clicking the bottom screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DsInput {
    A,
    B,
    X,
    Y,
    L,
    R,
    Start,
    Select,
    Up,
    Down,
    Left,
    Right,
}

impl DsInput {
    /// In the order melonDS's Input dialog lists them.
    pub const ALL: [Self; 12] = [
        Self::A,
        Self::B,
        Self::X,
        Self::Y,
        Self::L,
        Self::R,
        Self::Start,
        Self::Select,
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
    ];

    /// The bit this button sets in the core's key mask.
    #[must_use]
    pub const fn bit(self) -> u32 {
        match self {
            Self::A => keys::A,
            Self::B => keys::B,
            Self::X => keys::X,
            Self::Y => keys::Y,
            Self::L => keys::L,
            Self::R => keys::R,
            Self::Start => keys::START,
            Self::Select => keys::SELECT,
            Self::Up => keys::UP,
            Self::Down => keys::DOWN,
            Self::Left => keys::LEFT,
            Self::Right => keys::RIGHT,
        }
    }

    /// What the Input dialog calls it, in the UI's language. The face
    /// buttons are printed on the console and read the same everywhere.
    #[must_use]
    pub fn label(self, tr: &crate::i18n::I18nMap) -> &str {
        use crate::i18n::I18nKey as K;
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::X => "X",
            Self::Y => "Y",
            Self::L => "L",
            Self::R => "R",
            Self::Start => tr.t(K::ButtonStart),
            Self::Select => tr.t(K::ButtonSelect),
            Self::Up => tr.t(K::DirUp),
            Self::Down => tr.t(K::DirDown),
            Self::Left => tr.t(K::DirLeft),
            Self::Right => tr.t(K::DirRight),
        }
    }

    /// melonDS's default key for this button.
    const fn default_key(self) -> egui::Key {
        match self {
            Self::A => egui::Key::X,
            Self::B => egui::Key::Z,
            Self::X => egui::Key::S,
            Self::Y => egui::Key::A,
            Self::L => egui::Key::Q,
            Self::R => egui::Key::W,
            Self::Start => egui::Key::Enter,
            Self::Select => egui::Key::Backspace,
            Self::Up => egui::Key::ArrowUp,
            Self::Down => egui::Key::ArrowDown,
            Self::Left => egui::Key::ArrowLeft,
            Self::Right => egui::Key::ArrowRight,
        }
    }

    /// The default stick direction: the left stick is the D-pad.
    fn default_axis(self) -> Option<&'static str> {
        match self {
            Self::Up => Some("LeftStickY+"),
            Self::Down => Some("LeftStickY-"),
            Self::Left => Some("LeftStickX-"),
            Self::Right => Some("LeftStickX+"),
            _ => None,
        }
    }

    /// The default pad button.
    ///
    /// The face buttons go by **position**, not by label: the DS's A is its
    /// right-hand face button and its B the bottom one, which is where a modern
    /// pad's East and South sit. Following the letters instead would put A and
    /// B where a player's thumb does not expect them.
    const fn default_button(self) -> gilrs::Button {
        match self {
            Self::A => gilrs::Button::East,
            Self::B => gilrs::Button::South,
            Self::X => gilrs::Button::North,
            Self::Y => gilrs::Button::West,
            Self::L => gilrs::Button::LeftTrigger,
            Self::R => gilrs::Button::RightTrigger,
            Self::Start => gilrs::Button::Start,
            Self::Select => gilrs::Button::Select,
            Self::Up => gilrs::Button::DPadUp,
            Self::Down => gilrs::Button::DPadDown,
            Self::Left => gilrs::Button::DPadLeft,
            Self::Right => gilrs::Button::DPadRight,
        }
    }
}

/// What one DS button is bound to. Any part may be unbound.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Binding {
    /// An `egui::Key` by its own name, as `Key::name` spells it.
    pub key: Option<String>,
    /// A `gilrs::Button` by the name in [`PAD_BUTTONS`].
    pub button: Option<String>,
    /// A stick direction by the name in [`STICK_DIRECTIONS`]. A file without
    /// the field reads as [`AXIS_UNREAD`], which [`Bindings`] then turns into
    /// the default; see the module's Sticks note.
    #[serde(default = "axis_unread")]
    pub axis: Option<String>,
}

/// What an `axis` missing from the file reads as, before [`Bindings`] puts
/// the default in its place. Not a name any stick direction has.
const AXIS_UNREAD: &str = "?";

fn axis_unread() -> Option<String> {
    Some(AXIS_UNREAD.to_owned())
}

impl Binding {
    /// The key this is bound to, if the name still means something.
    #[must_use]
    pub fn key(&self) -> Option<egui::Key> {
        self.key.as_deref().and_then(egui::Key::from_name)
    }

    /// The pad button this is bound to, if the name still means something.
    #[must_use]
    pub fn button(&self) -> Option<gilrs::Button> {
        self.button.as_deref().and_then(button_from_name)
    }

    /// The stick direction this is bound to, if the name still means
    /// something.
    #[must_use]
    pub fn axis(&self) -> Option<StickDirection> {
        self.axis.as_deref().and_then(axis_from_name)
    }
}

/// The whole map, one entry per DS button.
///
/// A `Vec` of pairs rather than a map keyed by [`DsInput`]: it keeps the JSON
/// in the dialog's order, which is what makes a hand-edited file readable.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(transparent)]
pub struct Bindings(Vec<(DsInput, Binding)>);

impl<'de> serde::Deserialize<'de> for Bindings {
    /// As written, except that an `axis` the file does not mention becomes
    /// that button's default stick direction.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut entries = Vec::<(DsInput, Binding)>::deserialize(deserializer)?;
        for (input, binding) in &mut entries {
            if binding.axis.as_deref() == Some(AXIS_UNREAD) {
                binding.axis = input.default_axis().map(str::to_owned);
            }
        }
        Ok(Self(entries))
    }
}

impl Default for Bindings {
    /// melonDS's defaults.
    fn default() -> Self {
        Self(
            DsInput::ALL
                .into_iter()
                .map(|input| {
                    (
                        input,
                        Binding {
                            key: Some(input.default_key().name().to_owned()),
                            button: Some(button_name(input.default_button()).to_owned()),
                            axis: input.default_axis().map(str::to_owned),
                        },
                    )
                })
                .collect(),
        )
    }
}

impl Bindings {
    /// Every DS button and what it is bound to, in the dialog's order.
    ///
    /// A button missing from the file reads as unbound rather than as an error,
    /// and one named twice keeps the first — so a hand-edited file is always
    /// usable, however odd.
    pub fn entries(&self) -> impl Iterator<Item = (DsInput, Binding)> {
        DsInput::ALL.into_iter().map(|input| (input, self.get(input)))
    }

    /// What `input` is bound to, or nothing.
    #[must_use]
    pub fn get(&self, input: DsInput) -> Binding {
        self.0.iter().find(|(it, _)| *it == input).map(|(_, b)| b.clone()).unwrap_or_default()
    }

    /// Bind `input`, replacing whatever it had.
    pub fn set(&mut self, input: DsInput, binding: Binding) {
        match self.0.iter_mut().find(|(it, _)| *it == input) {
            Some(slot) => slot.1 = binding,
            None => self.0.push((input, binding)),
        }
    }

    /// Bind `input`'s key, taking it off whatever else had it.
    ///
    /// Exclusive because two DS buttons on one key is never what somebody
    /// meant: the second one silently shadows the first, and the dialog would
    /// show a map that does not behave the way it reads.
    pub fn bind_key(&mut self, input: DsInput, key: egui::Key) {
        for (other, binding) in &mut self.0 {
            if *other != input && binding.key() == Some(key) {
                binding.key = None;
            }
        }
        let mut binding = self.get(input);
        binding.key = Some(key.name().to_owned());
        self.set(input, binding);
    }

    /// Bind `input`'s pad button, taking it off whatever else had it.
    pub fn bind_button(&mut self, input: DsInput, button: gilrs::Button) {
        for (other, binding) in &mut self.0 {
            if *other != input && binding.button() == Some(button) {
                binding.button = None;
            }
        }
        let mut binding = self.get(input);
        binding.button = Some(button_name(button).to_owned());
        self.set(input, binding);
    }

    /// Bind `input`'s stick direction, taking it off whatever else had it.
    pub fn bind_axis(&mut self, input: DsInput, direction: StickDirection) {
        for (other, binding) in &mut self.0 {
            if *other != input && binding.axis() == Some(direction) {
                binding.axis = None;
            }
        }
        let mut binding = self.get(input);
        binding.axis = Some(direction.name().to_owned());
        self.set(input, binding);
    }

    /// Leave `input` with no key, no pad button, or no stick direction.
    pub fn clear(&mut self, input: DsInput, device: Device) {
        let mut binding = self.get(input);
        match device {
            Device::Keyboard => binding.key = None,
            Device::Pad => binding.button = None,
            Device::Stick => binding.axis = None,
        }
        self.set(input, binding);
    }

    /// The DS key mask the keyboard is holding, plus any key pressed during
    /// this pass even if it was already let go: a tap shorter than a repaint
    /// otherwise never reaches the console (the keyboard's version of
    /// [`crate::pad`]'s Latency note).
    #[must_use]
    pub fn key_mask(&self, input: &egui::InputState) -> u32 {
        let tapped = |key: egui::Key| {
            input.events.iter().any(|event| {
                matches!(event, egui::Event::Key { key: k, pressed: true, .. } if *k == key)
            })
        };
        self.entries()
            .filter(|(_, binding)| {
                binding.key().is_some_and(|key| input.key_down(key) || tapped(key))
            })
            .fold(0, |mask, (it, _)| mask | it.bit())
    }

    /// The bit `button` contributes to the key mask, or 0 if nothing is bound
    /// to it.
    ///
    /// The event-driven counterpart of [`Self::pad_mask`]: that one asks the
    /// pad what is *held*, this one turns a press that has already been and
    /// gone into the same mask. See [`crate::pad`]'s Latency note.
    #[must_use]
    pub fn button_bit(&self, button: gilrs::Button) -> u32 {
        self.entries()
            .find(|(_, binding)| binding.button() == Some(button))
            .map_or(0, |(input, _)| input.bit())
    }

    /// Whether any DS button answers to `button`.
    #[must_use]
    pub fn is_bound(&self, button: gilrs::Button) -> bool {
        self.button_bit(button) != 0
    }

    /// The DS key mask one pad is holding, its buttons and its sticks.
    #[must_use]
    pub fn pad_mask(&self, pad: &gilrs::Gamepad<'_>) -> u32 {
        self.entries()
            .filter(|(_, binding)| {
                binding.button().is_some_and(|b| pad.is_pressed(b))
                    || binding.axis().is_some_and(|axis| axis.held(pad))
            })
            .fold(0, |mask, (it, _)| mask | it.bit())
    }
}

/// Which part of a binding is being edited.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Device {
    Keyboard,
    Pad,
    Stick,
}

/// Past this, a stick counts as pushed that way. Generous, because what it
/// stands in for is a switch — an eighth of a push registering as "left" would
/// make menus unusable.
pub const STICK_THRESHOLD: f32 = 0.5;

/// One direction of one stick: an axis and which end of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StickDirection {
    pub axis: gilrs::Axis,
    /// Whether the positive end (right, or up).
    pub positive: bool,
}

impl StickDirection {
    /// Whether `pad` is pushing this way, past [`STICK_THRESHOLD`].
    #[must_use]
    pub fn held(self, pad: &gilrs::Gamepad<'_>) -> bool {
        let value = pad.value(self.axis);
        if self.positive { value >= STICK_THRESHOLD } else { value <= -STICK_THRESHOLD }
    }

    /// What the Controls page shows: which stick, and an arrow.
    #[must_use]
    pub const fn label(self) -> &'static str {
        let right = matches!(self.axis, gilrs::Axis::RightStickX | gilrs::Axis::RightStickY);
        let vertical = matches!(self.axis, gilrs::Axis::LeftStickY | gilrs::Axis::RightStickY);
        match (right, vertical, self.positive) {
            (false, true, true) => "L-Stick ↑",
            (false, true, false) => "L-Stick ↓",
            (false, false, false) => "L-Stick ←",
            (false, false, true) => "L-Stick →",
            (true, true, true) => "R-Stick ↑",
            (true, true, false) => "R-Stick ↓",
            (true, false, false) => "R-Stick ←",
            (true, false, true) => "R-Stick →",
        }
    }

    /// The name it is stored under.
    #[must_use]
    pub fn name(self) -> &'static str {
        STICK_DIRECTIONS.iter().find(|(it, _)| *it == self).map_or("Unknown", |(_, name)| *name)
    }
}

/// Every stick direction the dialog offers, and the name it is stored under.
/// Up is the positive end of a `Y` axis, as gilrs reports it.
pub const STICK_DIRECTIONS: &[(StickDirection, &str)] = &[
    (StickDirection { axis: gilrs::Axis::LeftStickY, positive: true }, "LeftStickY+"),
    (StickDirection { axis: gilrs::Axis::LeftStickY, positive: false }, "LeftStickY-"),
    (StickDirection { axis: gilrs::Axis::LeftStickX, positive: false }, "LeftStickX-"),
    (StickDirection { axis: gilrs::Axis::LeftStickX, positive: true }, "LeftStickX+"),
    (StickDirection { axis: gilrs::Axis::RightStickY, positive: true }, "RightStickY+"),
    (StickDirection { axis: gilrs::Axis::RightStickY, positive: false }, "RightStickY-"),
    (StickDirection { axis: gilrs::Axis::RightStickX, positive: false }, "RightStickX-"),
    (StickDirection { axis: gilrs::Axis::RightStickX, positive: true }, "RightStickX+"),
];

/// The stick direction a stored name means, or nothing.
#[must_use]
pub fn axis_from_name(name: &str) -> Option<StickDirection> {
    STICK_DIRECTIONS.iter().find(|(_, it)| *it == name).map(|(direction, _)| *direction)
}

/// Every pad button the dialog offers, and the name it is stored under.
///
/// gilrs's own names, so a file says `East` where gilrs says `East`. `C`, `Z`
/// and `Mode` are left out: the first two exist for six-button arcade pads and
/// the third is the guide button, which the operating system usually takes.
pub const PAD_BUTTONS: &[(gilrs::Button, &str)] = &[
    (gilrs::Button::South, "South"),
    (gilrs::Button::East, "East"),
    (gilrs::Button::North, "North"),
    (gilrs::Button::West, "West"),
    (gilrs::Button::LeftTrigger, "LeftTrigger"),
    (gilrs::Button::LeftTrigger2, "LeftTrigger2"),
    (gilrs::Button::RightTrigger, "RightTrigger"),
    (gilrs::Button::RightTrigger2, "RightTrigger2"),
    (gilrs::Button::Select, "Select"),
    (gilrs::Button::Start, "Start"),
    (gilrs::Button::LeftThumb, "LeftThumb"),
    (gilrs::Button::RightThumb, "RightThumb"),
    (gilrs::Button::DPadUp, "DPadUp"),
    (gilrs::Button::DPadDown, "DPadDown"),
    (gilrs::Button::DPadLeft, "DPadLeft"),
    (gilrs::Button::DPadRight, "DPadRight"),
];

/// The name `button` is stored under, or `"Unknown"` for one the dialog does
/// not offer.
#[must_use]
pub fn button_name(button: gilrs::Button) -> &'static str {
    PAD_BUTTONS.iter().find(|(it, _)| *it == button).map_or("Unknown", |(_, name)| *name)
}

/// The button a stored name means, or nothing.
#[must_use]
pub fn button_from_name(name: &str) -> Option<gilrs::Button> {
    PAD_BUTTONS.iter().find(|(_, it)| *it == name).map(|(button, _)| *button)
}

#[cfg(test)]
mod tests {
    use super::{
        Binding, Bindings, Device, DsInput, PAD_BUTTONS, STICK_DIRECTIONS, axis_from_name,
        button_from_name, button_name,
    };

    /// The event-latched half of pad input: a press that has already ended has
    /// to reach the same bit `pad_mask` would have produced for it while held.
    /// See [`crate::pad`]'s Latency note.
    #[test]
    fn a_pad_button_maps_to_the_bit_its_binding_names() {
        let bindings = Bindings::default();
        assert_eq!(bindings.button_bit(gilrs::Button::East), DsInput::A.bit());
        assert_eq!(bindings.button_bit(gilrs::Button::South), DsInput::B.bit());
        assert_eq!(bindings.button_bit(gilrs::Button::Start), DsInput::Start.bit());
        assert_eq!(bindings.button_bit(gilrs::Button::LeftThumb), 0, "nothing is bound to it");
    }

    /// The speed button steps the emulation only while it is free -- a user who
    /// binds it to a DS button gets the DS button.
    #[test]
    fn the_speed_button_is_free_until_it_is_bound() {
        let mut bindings = Bindings::default();
        assert!(!bindings.is_bound(crate::pad::SPEED_BUTTON));
        bindings.bind_button(DsInput::Select, crate::pad::SPEED_BUTTON);
        assert!(bindings.is_bound(crate::pad::SPEED_BUTTON));
        assert_eq!(bindings.button_bit(crate::pad::SPEED_BUTTON), DsInput::Select.bit());
    }

    /// Every default has to survive being written out and read back, or the
    /// first save would silently unbind the controls.
    #[test]
    fn the_defaults_round_trip_through_their_names() {
        let bindings = Bindings::default();
        for (input, binding) in bindings.entries() {
            assert!(binding.key().is_some(), "{input:?} lost its key");
            assert!(binding.button().is_some(), "{input:?} lost its pad button");
        }
        let json = serde_json::to_string(&bindings).expect("serialisable");
        let back: Bindings = serde_json::from_str(&json).expect("readable");
        assert_eq!(back, bindings);
    }

    /// The defaults are melonDS's, and getting one wrong is the sort of thing
    /// nobody notices until a game will not start.
    #[test]
    fn the_defaults_are_the_ones_melonds_ships() {
        let bindings = Bindings::default();
        for (input, key, button) in [
            (DsInput::A, "X", "East"),
            (DsInput::B, "Z", "South"),
            (DsInput::X, "S", "North"),
            (DsInput::Y, "A", "West"),
            (DsInput::Start, "Enter", "Start"),
            (DsInput::Select, "Backspace", "Select"),
            // egui spells the arrow keys without the prefix its variants carry;
            // this is the name that goes in the file, so it is the one checked.
            (DsInput::Up, "Up", "DPadUp"),
        ] {
            let binding = bindings.get(input);
            assert_eq!(binding.key.as_deref(), Some(key), "{input:?}");
            assert_eq!(binding.button.as_deref(), Some(button), "{input:?}");
        }
    }

    /// Two DS buttons on one key is never intended: the second shadows the
    /// first, and the dialog would show a map that does not behave as it reads.
    #[test]
    fn binding_a_key_takes_it_off_whatever_had_it() {
        let mut bindings = Bindings::default();
        // `Z` is B by default; give it to A instead.
        bindings.bind_key(DsInput::A, egui::Key::Z);
        assert_eq!(bindings.get(DsInput::A).key.as_deref(), Some("Z"));
        assert_eq!(bindings.get(DsInput::B).key, None, "B kept a key that moved to A");
        // The pad half is untouched by a keyboard rebind.
        assert_eq!(bindings.get(DsInput::B).button.as_deref(), Some("South"));
    }

    #[test]
    fn binding_a_pad_button_takes_it_off_whatever_had_it() {
        let mut bindings = Bindings::default();
        bindings.bind_button(DsInput::L, gilrs::Button::East);
        assert_eq!(bindings.get(DsInput::L).button.as_deref(), Some("East"));
        assert_eq!(bindings.get(DsInput::A).button, None);
    }

    #[test]
    fn clearing_leaves_the_other_half_alone() {
        let mut bindings = Bindings::default();
        bindings.clear(DsInput::A, Device::Keyboard);
        assert_eq!(bindings.get(DsInput::A).key, None);
        assert_eq!(bindings.get(DsInput::A).button.as_deref(), Some("East"));
    }

    /// A file from another version must leave the emulator startable, with the
    /// names it does not know simply unbound.
    #[test]
    fn an_unknown_name_reads_as_unbound() {
        let json = r#"[["a", {"key": "NoSuchKey", "button": "NoSuchButton"}]]"#;
        let bindings: Bindings = serde_json::from_str(json).expect("readable");
        let binding = bindings.get(DsInput::A);
        assert!(binding.key().is_none() && binding.button().is_none());
        // And a button the file omits entirely.
        assert_eq!(bindings.get(DsInput::Start), Binding::default());
    }

    /// A file from before sticks were bindable has no `axis`; the left stick
    /// must keep driving the D-pad rather than go dead on upgrade.
    #[test]
    fn a_file_without_sticks_reads_as_the_default_sticks() {
        let json = r#"[["up", {"key": "W", "button": "DPadUp"}], ["a", {"key": "X"}]]"#;
        let bindings: Bindings = serde_json::from_str(json).expect("readable");
        assert_eq!(bindings.get(DsInput::Up).axis.as_deref(), Some("LeftStickY+"));
        assert_eq!(bindings.get(DsInput::A).axis, None, "A has no default direction");
        // A stick deliberately unbound stays unbound.
        let json = r#"[["up", {"key": "W", "axis": null}]]"#;
        let bindings: Bindings = serde_json::from_str(json).expect("readable");
        assert_eq!(bindings.get(DsInput::Up).axis, None);
    }

    #[test]
    fn binding_a_stick_direction_takes_it_off_whatever_had_it() {
        let mut bindings = Bindings::default();
        let up = axis_from_name("LeftStickY+").expect("offered");
        bindings.bind_axis(DsInput::X, up);
        assert_eq!(bindings.get(DsInput::X).axis(), Some(up));
        assert_eq!(bindings.get(DsInput::Up).axis, None);
        bindings.clear(DsInput::X, Device::Stick);
        assert_eq!(bindings.get(DsInput::X).axis, None);
        assert_eq!(bindings.get(DsInput::X).button.as_deref(), Some("North"));
    }

    #[test]
    fn every_offered_stick_direction_round_trips() {
        for (direction, name) in STICK_DIRECTIONS {
            assert_eq!(direction.name(), *name);
            assert_eq!(axis_from_name(name), Some(*direction));
        }
        let right = Bindings::default();
        assert!(
            right.entries().all(|(_, b)| !b.axis.unwrap_or_default().starts_with("Right")),
            "the right stick is free out of the box"
        );
    }

    #[test]
    fn every_offered_pad_button_round_trips() {
        for (button, name) in PAD_BUTTONS {
            assert_eq!(button_name(*button), *name);
            assert_eq!(button_from_name(name), Some(*button));
        }
        assert_eq!(button_from_name("nonsense"), None);
        assert_eq!(button_name(gilrs::Button::Mode), "Unknown", "a button not offered");
    }

    /// No two DS buttons may share a key or a button out of the box.
    #[test]
    fn the_defaults_do_not_collide() {
        let bindings = Bindings::default();
        let mut keys: Vec<String> = Vec::new();
        let mut buttons: Vec<String> = Vec::new();
        for (_, binding) in bindings.entries() {
            if let Some(key) = binding.key {
                assert!(!keys.contains(&key), "{key} is bound twice");
                keys.push(key);
            }
            if let Some(button) = binding.button {
                assert!(!buttons.contains(&button), "{button} is bound twice");
                buttons.push(button);
            }
        }
        assert_eq!(keys.len(), DsInput::ALL.len());
        assert_eq!(buttons.len(), DsInput::ALL.len());
    }
}
