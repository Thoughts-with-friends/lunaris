//! Which keys and which pad inputs each DS button answers to.
//!
//! # Why this is a setting rather than a constant
//!
//! The defaults are melonDS's own, and most people never touch them. But a
//! keyboard that is not US QWERTY puts `Z` and `X` somewhere else entirely, and
//! a pad whose face buttons are labelled the other way round needs the two
//! swapped — neither of which a fixed table can answer. So the whole map is
//! saved with the rest of the instance's settings and edited in
//! `Settings ▸ Controls`. Whole maps can also be kept as named [`Preset`]s,
//! one file each in the instance's `keybinding_presets` folder, and swapped in
//! at once.
//!
//! # Chords
//!
//! Each DS button has a list of **chords**, any of which presses it, as many
//! as wanted — the way PPSSPP takes several inputs per button. A chord is one
//! input, or several that have to be held together (`Shift + X`,
//! `LeftTrigger2 + South`), all from the keyboard or all from a controller. A
//! controller chord takes buttons and stick directions alike — a stick pushed
//! one way is just another thing that can be held — so out of the box Up is
//! the Up arrow, `DPadUp`, and the left stick pushed up.
//!
//! When one chord is held in full, the chords inside it do not also fire:
//! holding `Shift + X` presses whatever `Shift + X` is bound to, not that and
//! whatever plain `X` is bound to as well.
//!
//! # How it is stored
//!
//! By **name**, not by number: `"X"` and `"East"` rather than the discriminants
//! `egui::Key` and `gilrs::Button` happen to have today. A settings file
//! written by one version has to keep meaning the same thing after either
//! library renumbers its enum, and a person editing the JSON by hand should be
//! able to read it.
//!
//! A chord with a name this version does not know is left inert rather than
//! refused — a file from a newer version must not stop the emulator starting.
//!
//! Older files read into the list: the keyboard and two controller slots of
//! the version before, and the single `key`, `button` and `axis` before that.
//! One from before sticks were bindable, with no `axis` at all, gets the
//! default stick directions rather than none, so nobody's stick stops working
//! on upgrade.

use std::path::PathBuf;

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
    const fn default_axis(self) -> Option<&'static str> {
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

/// A keyboard modifier, which egui reports apart from the keys.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Modifier {
    Shift,
    Ctrl,
    Alt,
}

const MODIFIERS: [(Modifier, &str); 3] =
    [(Modifier::Shift, "Shift"), (Modifier::Ctrl, "Ctrl"), (Modifier::Alt, "Alt")];

impl Modifier {
    const fn held(self, modifiers: egui::Modifiers) -> bool {
        match self {
            Self::Shift => modifiers.shift,
            Self::Ctrl => modifiers.ctrl,
            Self::Alt => modifiers.alt,
        }
    }
}

/// One thing that can be held: part of a chord.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Key(egui::Key),
    Modifier(Modifier),
    Button(gilrs::Button),
    Stick(StickDirection),
}

impl Part {
    /// The part a stored name means, or nothing. The four name spaces do not
    /// overlap, so a name alone says which kind it is.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        if let Some((m, _)) = MODIFIERS.iter().find(|(_, it)| *it == name) {
            return Some(Self::Modifier(*m));
        }
        if let Some(button) = button_from_name(name) {
            return Some(Self::Button(button));
        }
        if let Some(direction) = axis_from_name(name) {
            return Some(Self::Stick(direction));
        }
        egui::Key::from_name(name).map(Self::Key)
    }

    /// The name it is stored under.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Key(key) => key.name(),
            Self::Modifier(m) => MODIFIERS.iter().find(|(it, _)| *it == m).map_or("?", |(_, n)| n),
            Self::Button(button) => button_name(button),
            Self::Stick(direction) => direction.name(),
        }
    }

    /// Whether this is a controller's input rather than the keyboard's.
    #[must_use]
    pub const fn is_pad(self) -> bool {
        matches!(self, Self::Button(_) | Self::Stick(_))
    }

    /// What the Controls page shows for it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Stick(direction) => direction.label(),
            other => other.name(),
        }
    }
}

/// The parts `names` mean, or nothing if any of them means nothing (an inert
/// chord) or there are none.
fn chord(names: &[String]) -> Option<Vec<Part>> {
    if names.is_empty() {
        return None;
    }
    names.iter().map(|name| Part::from_name(name)).collect()
}

/// Whether `inner` is a strict subset of `outer`.
fn strict_subset(inner: &[Part], outer: &[Part]) -> bool {
    inner.len() < outer.len() && inner.iter().all(|part| outer.contains(part))
}

/// Whether two chords hold the same parts, in whatever order.
fn same_chord(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|name| b.contains(name))
}

/// The key mask of the chords `held` says are held in full, leaving out any
/// chord that a larger held chord contains (see the module's Chords note).
fn mask_of(chords: &[(u32, Vec<Part>)], held: impl Fn(Part) -> bool) -> u32 {
    let full: Vec<&(u32, Vec<Part>)> =
        chords.iter().filter(|(_, parts)| parts.iter().all(|part| held(*part))).collect();
    full.iter()
        .filter(|(_, parts)| !full.iter().any(|(_, other)| strict_subset(parts, other)))
        .fold(0, |mask, (bit, _)| mask | bit)
}

/// What one DS button is bound to: any number of chords, each from the
/// keyboard or from a controller, any of which presses it.
#[derive(Clone, Default, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(transparent)]
pub struct Binding {
    /// Each chord as the names of its parts: `egui::Key` names as `Key::name`
    /// spells them, `Shift`, `Ctrl` or `Alt`, and the names in
    /// [`PAD_BUTTONS`] and [`STICK_DIRECTIONS`].
    pub chords: Vec<Vec<String>>,
}

impl Binding {
    /// Chord `n` as the Controls page shows it.
    #[must_use]
    pub fn label(&self, n: usize) -> String {
        let Some(names) = self.chords.get(n) else { return "—".to_owned() };
        let labels: Vec<&str> = names
            .iter()
            .map(|name| Part::from_name(name).map_or(name.as_str(), |part| part.label()))
            .collect();
        labels.join(" + ")
    }

    /// Put `names` in place of the first chord on that side (keyboard or
    /// controller), or after the others if there is none.
    fn replace_first(&mut self, pad: bool, names: Vec<String>) {
        let side = |chord: &Vec<String>| chord_is_pad(chord) == Some(pad);
        match self.chords.iter_mut().find(|chord| side(chord)) {
            Some(chord) => *chord = names,
            None => self.chords.push(names),
        }
    }
}

/// Whether a chord is a controller's (`Some(true)`), the keyboard's
/// (`Some(false)`), or neither: empty, unknown or mixed.
fn chord_is_pad(names: &[String]) -> Option<bool> {
    let parts = chord(names)?;
    let pad = parts.first()?.is_pad();
    parts.iter().all(|part| part.is_pad() == pad).then_some(pad)
}

/// A [`Binding`] as a file may hold it: this version's list of chords, the
/// three slots of the version before, or the single `key`, `button` and
/// `axis` of an older one.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum StoredBinding {
    Chords(Vec<Vec<String>>),
    Fields(StoredFields),
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct StoredFields {
    keys: Vec<String>,
    pad: Vec<String>,
    pad2: Vec<String>,
    key: Option<String>,
    button: Option<String>,
    /// `None` when the file does not mention it, `Some(None)` when it says
    /// `null`.
    #[serde(deserialize_with = "present")]
    axis: Option<Option<String>>,
}

/// Tells a field set to `null` from one left out.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    <Option<String> as serde::Deserialize>::deserialize(d).map(Some)
}

impl StoredBinding {
    fn into_binding(self, input: DsInput) -> Binding {
        let fields = match self {
            Self::Chords(chords) => return Binding { chords },
            Self::Fields(fields) => fields,
        };
        let axis = match fields.axis {
            Some(axis) => axis,
            // A file from before sticks were bindable.
            None if fields.pad2.is_empty() => input.default_axis().map(str::to_owned),
            None => None,
        };
        let singles =
            [fields.key, fields.button, axis].into_iter().flatten().map(|name| vec![name]);
        let chords = [fields.keys, fields.pad, fields.pad2]
            .into_iter()
            .chain(singles)
            .filter(|chord| !chord.is_empty())
            .collect();
        Binding { chords }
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
    /// As written, with an older file's inputs moved into the list.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let entries = Vec::<(DsInput, StoredBinding)>::deserialize(deserializer)?;
        Ok(Self(entries.into_iter().map(|(input, b)| (input, b.into_binding(input))).collect()))
    }
}

impl Default for Bindings {
    /// melonDS's defaults, and the left stick as the D-pad.
    fn default() -> Self {
        Self(
            DsInput::ALL
                .into_iter()
                .map(|input| {
                    let key = input.default_key().name().to_owned();
                    let button = button_name(input.default_button()).to_owned();
                    let axis = input.default_axis().map(str::to_owned);
                    let chords = [Some(key), Some(button), axis].into_iter().flatten();
                    (input, Binding { chords: chords.map(|name| vec![name]).collect() })
                })
                .collect(),
        )
    }
}

/// Which chord of a DS button the Controls page is recording.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// Record over chord `n`.
    Replace(usize),
    /// Record a new chord after the others.
    Add,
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

    /// Record `parts` as `input`'s chord at `target`, taking the same chord
    /// off whatever else had it.
    ///
    /// Exclusive because two DS buttons on one chord is never what somebody
    /// meant: both fire at once, and the dialog would show a map that does not
    /// behave the way it reads.
    pub fn bind(&mut self, input: DsInput, target: Target, parts: &[Part]) {
        let names: Vec<String> = parts.iter().map(|part| part.name().to_owned()).collect();
        let mut binding = self.get(input);
        let at = match target {
            Target::Replace(n) if n < binding.chords.len() => n,
            _ => {
                binding.chords.push(Vec::new());
                binding.chords.len().saturating_sub(1)
            }
        };
        binding.chords[at].clone_from(&names);
        // The same chord twice on this button is one chord.
        let mut n = 0;
        binding.chords.retain(|chord| {
            let keep = n == at || !same_chord(chord, &names);
            n = n.saturating_add(1);
            keep
        });
        for (other, other_binding) in &mut self.0 {
            if *other != input {
                other_binding.chords.retain(|chord| !same_chord(chord, &names));
            }
        }
        self.set(input, binding);
    }

    /// Take chord `n` off `input`.
    pub fn remove(&mut self, input: DsInput, n: usize) {
        let mut binding = self.get(input);
        if n < binding.chords.len() {
            binding.chords.remove(n);
        }
        self.set(input, binding);
    }

    /// Every chord on one side (controller or keyboard), with the bit it
    /// presses.
    fn chords(&self, pad: bool) -> Vec<(u32, Vec<Part>)> {
        self.entries()
            .flat_map(|(input, binding)| {
                binding
                    .chords
                    .iter()
                    .filter(|names| chord_is_pad(names) == Some(pad))
                    .filter_map(|names| chord(names))
                    .map(|parts| (input.bit(), parts))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The DS key mask the keyboard is holding. A key pressed during this pass
    /// counts as held even if it was already let go: a tap shorter than a
    /// repaint otherwise never reaches the console (the keyboard's version of
    /// [`crate::pad`]'s Latency note).
    #[must_use]
    pub fn key_mask(&self, input: &egui::InputState) -> u32 {
        let tapped = |key: egui::Key| {
            input.events.iter().any(|event| {
                matches!(event, egui::Event::Key { key: k, pressed: true, .. } if *k == key)
            })
        };
        mask_of(&self.chords(false), |part| match part {
            Part::Key(key) => input.key_down(key) || tapped(key),
            Part::Modifier(m) => m.held(input.modifiers),
            Part::Button(_) | Part::Stick(_) => false,
        })
    }

    /// The DS key mask one pad is holding, its buttons and its sticks. A button
    /// in `pressed` counts as held even if it was already let go; see
    /// [`crate::pad`]'s Latency note.
    #[must_use]
    pub fn pad_mask(&self, pad: &gilrs::Gamepad<'_>, pressed: &[gilrs::Button]) -> u32 {
        mask_of(&self.chords(true), |part| match part {
            Part::Button(button) => pad.is_pressed(button) || pressed.contains(&button),
            Part::Stick(direction) => direction.held(pad),
            Part::Key(_) | Part::Modifier(_) => false,
        })
    }

    /// Whether any controller chord uses `button`.
    #[must_use]
    pub fn is_bound(&self, button: gilrs::Button) -> bool {
        self.chords(true).iter().any(|(_, parts)| parts.contains(&Part::Button(button)))
    }
}

/// Collects a chord for the Controls page: everything held from the first
/// press until all of it is let go, from whichever side (keyboard or
/// controller) was pressed first.
#[derive(Clone, Default, Debug)]
pub struct Capture {
    parts: Vec<Part>,
}

/// The most parts a chord takes; a hand pressing more is mashing.
pub const MAX_CHORD: usize = 4;

impl Capture {
    /// Note what is held now. Returns the chord once something was held and
    /// nothing is any more.
    pub fn update(&mut self, held: &[Part]) -> Option<Vec<Part>> {
        let side = self.parts.first().map(|first| first.is_pad());
        let held: Vec<Part> = held
            .iter()
            .copied()
            .filter(|part| side.is_none_or(|pad| part.is_pad() == pad))
            .collect();
        if held.is_empty() {
            return (!self.parts.is_empty()).then(|| std::mem::take(&mut self.parts));
        }
        let side = held[0].is_pad();
        for part in held {
            if part.is_pad() == side && !self.parts.contains(&part) && self.parts.len() < MAX_CHORD
            {
                self.parts.push(part);
            }
        }
        None
    }

    /// What has been held so far.
    #[must_use]
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    pub fn reset(&mut self) {
        self.parts.clear();
    }
}

/// The keyboard parts `input` holds now, keys pressed during this pass
/// included.
#[must_use]
pub fn held_keys(input: &egui::InputState) -> Vec<Part> {
    let mut held: Vec<Part> = MODIFIERS
        .iter()
        .filter(|(m, _)| m.held(input.modifiers))
        .map(|(m, _)| Part::Modifier(*m))
        .collect();
    for key in egui::Key::ALL {
        let tapped = input.events.iter().any(
            |event| matches!(event, egui::Event::Key { key: k, pressed: true, .. } if k == key),
        );
        if input.key_down(*key) || tapped {
            held.push(Part::Key(*key));
        }
    }
    held
}

/// A named map, offered in the Controls page's preset list.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Preset {
    pub name: String,
    pub bindings: Bindings,
}

/// The maps every build offers, by their i18n key.
#[must_use]
pub fn builtin_presets() -> Vec<(crate::i18n::I18nKey, Bindings)> {
    use crate::i18n::I18nKey as K;
    use egui::Key;

    let replace = |bindings: &mut Bindings, input: DsInput, part: Part| {
        let names = vec![part.name().to_owned()];
        for (_, binding) in &mut bindings.0 {
            binding.chords.retain(|chord| !same_chord(chord, &names));
        }
        let mut binding = bindings.get(input);
        binding.replace_first(part.is_pad(), names);
        bindings.set(input, binding);
    };

    let mut wasd = Bindings::default();
    for (input, key) in [
        (DsInput::Up, Key::W),
        (DsInput::Left, Key::A),
        (DsInput::Down, Key::S),
        (DsInput::Right, Key::D),
        (DsInput::A, Key::L),
        (DsInput::B, Key::K),
        (DsInput::X, Key::I),
        (DsInput::Y, Key::J),
        (DsInput::L, Key::Q),
        (DsInput::R, Key::E),
        (DsInput::Start, Key::Enter),
        (DsInput::Select, Key::Backspace),
    ] {
        replace(&mut wasd, input, Part::Key(key));
    }

    // The letters printed on an Xbox-style pad: A at the bottom, B on the right.
    let mut by_label = Bindings::default();
    for (input, button) in [
        (DsInput::A, gilrs::Button::South),
        (DsInput::B, gilrs::Button::East),
        (DsInput::X, gilrs::Button::West),
        (DsInput::Y, gilrs::Button::North),
    ] {
        replace(&mut by_label, input, Part::Button(button));
    }

    vec![
        (K::PresetMelonds, Bindings::default()),
        (K::PresetWasd, wasd),
        (K::PresetPadLabels, by_label),
    ]
}

/// Where `instance`'s presets are kept: one `<name>.json` each.
fn presets_dir(instance: u32) -> PathBuf {
    crate::file::settings::instance_data_dir(instance, "keybinding_presets")
}

/// The file a preset called `name` goes in: the name, with what a file name
/// cannot hold replaced.
fn preset_file(instance: u32, name: &str) -> PathBuf {
    let stem: String = name
        .trim()
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect();
    presets_dir(instance).join(format!("{}.json", stem.trim_end_matches('.')))
}

/// `instance`'s presets, sorted by name. A file that does not read is
/// skipped; one without a `name` is called after its file.
#[must_use]
pub fn load_presets(instance: u32) -> Vec<Preset> {
    #[derive(serde::Deserialize)]
    struct File {
        #[serde(default)]
        name: String,
        bindings: Bindings,
    }
    let Ok(dir) = std::fs::read_dir(presets_dir(instance)) else { return Vec::new() };
    let mut presets: Vec<Preset> = dir
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| {
            let file: File = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
            let name = if file.name.is_empty() { stem? } else { file.name };
            Some(Preset { name, bindings: file.bindings })
        })
        .collect();
    presets.sort_by_key(|preset| preset.name.to_lowercase());
    presets
}

/// Write one of `instance`'s presets, replacing any of the same name; logs
/// rather than fails.
pub fn save_preset(instance: u32, preset: &Preset) {
    let path = preset_file(instance, &preset.name);
    let written = std::fs::create_dir_all(presets_dir(instance))
        .and_then(|()| serde_json::to_string_pretty(preset).map_err(std::io::Error::other))
        .and_then(|json| std::fs::write(&path, json));
    if let Err(e) = written {
        log::warn!("could not write {}: {e}", path.display());
    }
}

/// Delete one of `instance`'s presets; logs rather than fails.
pub fn delete_preset(instance: u32, name: &str) {
    let path = preset_file(instance, name);
    if let Err(e) = std::fs::remove_file(&path) {
        log::warn!("could not delete {}: {e}", path.display());
    }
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
    use super::*;

    fn names(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|it| (*it).to_owned()).collect()
    }

    fn chords(list: &[&[&str]]) -> Vec<Vec<String>> {
        list.iter().map(|chord| names(chord)).collect()
    }

    /// A chord's mask with `held` held, through the same filter the real
    /// inputs go through.
    fn mask(bindings: &Bindings, pad: bool, held: &[Part]) -> u32 {
        mask_of(&bindings.chords(pad), |part| held.contains(&part))
    }

    /// The speed button steps the emulation only while it is free -- a user who
    /// binds it to a DS button gets the DS button.
    #[test]
    fn the_speed_button_is_free_until_it_is_bound() {
        let mut bindings = Bindings::default();
        assert!(!bindings.is_bound(crate::pad::SPEED_BUTTON));
        bindings.bind(DsInput::Select, Target::Add, &[Part::Button(crate::pad::SPEED_BUTTON)]);
        assert!(bindings.is_bound(crate::pad::SPEED_BUTTON));
    }

    /// Every default has to survive being written out and read back, or the
    /// first save would silently unbind the controls.
    #[test]
    fn the_defaults_round_trip_through_their_names() {
        let bindings = Bindings::default();
        for (input, binding) in bindings.entries() {
            assert!(binding.chords.iter().all(|chord| chord_is_pad(chord).is_some()), "{input:?}");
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
        ] {
            assert_eq!(bindings.get(input).chords, chords(&[&[key], &[button]]), "{input:?}");
        }
        // egui spells the arrow keys without the prefix its variants carry;
        // this is the name that goes in the file, so it is the one checked.
        assert_eq!(
            bindings.get(DsInput::Up).chords,
            chords(&[&["Up"], &["DPadUp"], &["LeftStickY+"]])
        );
    }

    /// Two DS buttons on one chord is never intended: both would fire.
    #[test]
    fn binding_a_chord_takes_it_off_whatever_had_it() {
        let mut bindings = Bindings::default();
        // `Z` is B by default; record it over A's key.
        bindings.bind(DsInput::A, Target::Replace(0), &[Part::Key(egui::Key::Z)]);
        assert_eq!(bindings.get(DsInput::A).chords, chords(&[&["Z"], &["East"]]));
        assert_eq!(bindings.get(DsInput::B).chords, chords(&[&["South"]]), "B lost only Z");

        // A stick direction moves the same way, and Add appends.
        let up = Part::Stick(axis_from_name("LeftStickY+").expect("offered"));
        bindings.bind(DsInput::X, Target::Add, &[up]);
        assert_eq!(
            bindings.get(DsInput::X).chords,
            chords(&[&["S"], &["North"], &["LeftStickY+"]])
        );
        assert_eq!(bindings.get(DsInput::Up).chords, chords(&[&["Up"], &["DPadUp"]]));

        // Recording a chord the button already has elsewhere keeps one copy.
        bindings.bind(DsInput::X, Target::Replace(0), &[Part::Button(gilrs::Button::North)]);
        assert_eq!(bindings.get(DsInput::X).chords, chords(&[&["North"], &["LeftStickY+"]]));
    }

    /// A chord is a different chord from each of its parts.
    #[test]
    fn a_chord_does_not_take_its_parts() {
        let mut bindings = Bindings::default();
        let chord = [Part::Button(gilrs::Button::LeftTrigger2), Part::Button(gilrs::Button::South)];
        bindings.bind(DsInput::Select, Target::Add, &chord);
        assert_eq!(bindings.get(DsInput::B).chords, chords(&[&["Z"], &["South"]]));
        assert_eq!(bindings.get(DsInput::Select).chords[2], names(&["LeftTrigger2", "South"]));
    }

    /// Holding a chord presses its button and not those of the chords inside
    /// it; holding only part of it presses only what that part is bound to.
    #[test]
    fn a_held_chord_hides_the_chords_inside_it() {
        let mut bindings = Bindings::default();
        let (lt2, south) =
            (Part::Button(gilrs::Button::LeftTrigger2), Part::Button(gilrs::Button::South));
        bindings.bind(DsInput::Select, Target::Add, &[lt2, south]);

        assert_eq!(mask(&bindings, true, &[south]), DsInput::B.bit());
        assert_eq!(mask(&bindings, true, &[lt2]), 0, "nothing is bound to LT2 alone");
        assert_eq!(mask(&bindings, true, &[lt2, south]), DsInput::Select.bit(), "not B too");
        // Something else held at the same time still counts.
        let east = Part::Button(gilrs::Button::East);
        assert_eq!(
            mask(&bindings, true, &[lt2, south, east]),
            DsInput::Select.bit() | DsInput::A.bit()
        );

        // And on the keyboard, with a modifier.
        let shift = Part::Modifier(Modifier::Shift);
        bindings.bind(DsInput::Start, Target::Add, &[shift, Part::Key(egui::Key::X)]);
        assert_eq!(mask(&bindings, false, &[Part::Key(egui::Key::X)]), DsInput::A.bit());
        assert_eq!(mask(&bindings, false, &[shift, Part::Key(egui::Key::X)]), DsInput::Start.bit());
    }

    #[test]
    fn removing_takes_only_that_chord() {
        let mut bindings = Bindings::default();
        bindings.remove(DsInput::A, 0);
        assert_eq!(bindings.get(DsInput::A).chords, chords(&[&["East"]]));
        bindings.remove(DsInput::A, 5);
        assert_eq!(bindings.get(DsInput::A).chords, chords(&[&["East"]]), "out of range: nothing");
    }

    /// A file from another version must leave the emulator startable, with the
    /// chords it does not understand inert.
    #[test]
    fn an_unknown_name_leaves_the_chord_inert() {
        let json = r#"[["a", [["X", "NoSuchKey"], ["East"]]]]"#;
        let bindings: Bindings = serde_json::from_str(json).expect("readable");
        assert_eq!(mask(&bindings, false, &[Part::Key(egui::Key::X)]), 0);
        assert_eq!(mask(&bindings, true, &[Part::Button(gilrs::Button::East)]), DsInput::A.bit());
        // And a button the file omits entirely.
        assert_eq!(bindings.get(DsInput::Start), Binding::default());
    }

    /// Both older layouts read into the list: the three slots of the version
    /// before, and the single key, button and stick before that -- with the
    /// default sticks for a file from before sticks were bindable.
    #[test]
    fn older_files_read_into_the_list() {
        let json = r#"[["a", {"keys": ["Shift", "X"], "pad": ["East"], "pad2": []}],
                       ["up", {"key": "W", "button": "DPadUp", "axis": "RightStickY+"}],
                       ["down", {"key": "S", "button": "DPadDown"}],
                       ["left", {"key": "A", "axis": null}]]"#;
        let bindings: Bindings = serde_json::from_str(json).expect("readable");
        assert_eq!(bindings.get(DsInput::A).chords, chords(&[&["Shift", "X"], &["East"]]));
        assert_eq!(
            bindings.get(DsInput::Up).chords,
            chords(&[&["W"], &["DPadUp"], &["RightStickY+"]])
        );
        assert_eq!(
            bindings.get(DsInput::Down).chords,
            chords(&[&["S"], &["DPadDown"], &["LeftStickY-"]]),
            "the default stick"
        );
        assert_eq!(bindings.get(DsInput::Left).chords, chords(&[&["A"]]), "unbound stays so");
    }

    #[test]
    fn every_part_name_round_trips_and_none_overlap() {
        let mut seen = Vec::new();
        let parts = PAD_BUTTONS
            .iter()
            .map(|(b, _)| Part::Button(*b))
            .chain(STICK_DIRECTIONS.iter().map(|(d, _)| Part::Stick(*d)))
            .chain(MODIFIERS.iter().map(|(m, _)| Part::Modifier(*m)))
            .chain(egui::Key::ALL.iter().map(|k| Part::Key(*k)));
        for part in parts {
            assert_eq!(Part::from_name(part.name()), Some(part), "{part:?}");
            assert!(!seen.contains(&part.name()), "{} names two parts", part.name());
            seen.push(part.name());
        }
        assert_eq!(button_name(gilrs::Button::Mode), "Unknown", "a button not offered");
    }

    #[test]
    fn a_capture_is_one_side_held_until_all_is_let_go() {
        let (a, b) = (Part::Key(egui::Key::A), Part::Key(egui::Key::B));
        let south = Part::Button(gilrs::Button::South);
        let mut capture = Capture::default();
        assert_eq!(capture.update(&[]), None, "nothing yet");
        assert_eq!(capture.update(&[a]), None);
        assert_eq!(capture.update(&[a, b, south]), None, "the pad is the other side");
        assert_eq!(capture.update(&[south]), Some(vec![a, b]), "the keys were let go");
        assert!(capture.parts().is_empty());
    }

    /// No two DS buttons may share a chord out of the box, in any preset.
    #[test]
    fn no_preset_binds_one_chord_twice() {
        for (name, bindings) in builtin_presets() {
            let mut seen: Vec<Vec<String>> = Vec::new();
            for (_, binding) in bindings.entries() {
                for chord in binding.chords {
                    assert!(!seen.iter().any(|it| same_chord(it, &chord)), "{name:?}: {chord:?}");
                    seen.push(chord);
                }
            }
        }
    }

    #[test]
    fn a_preset_file_is_named_after_the_preset() {
        let path = preset_file(2, "My: pad/keys");
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("My_ pad_keys.json"));
        assert!(path.parent().is_some_and(|dir| dir.ends_with("instance2/keybinding_presets")));
    }
}
