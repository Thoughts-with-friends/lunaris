//! Every translatable string, as a key with its English.
//!
//! English is the only language built in. Every other one is a file in
//! `locales/` beside the executable, read at run time (see [`super`]).

/// Declare [`I18nKey`] from `Key => "English"` pairs.
///
/// One list, so a key and its English cannot drift apart, and every key gets
/// its serialised name (snake case) from serde rather than from a second list.
macro_rules! i18n_keys {
    ($($key:ident => $english:expr),* $(,)?) => {
        /// Every translatable string in the front end.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[derive(serde::Serialize, serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum I18nKey {
            $(#[doc=$english]$key,)*
            /// Where an unknown key in a locale file lands, so a file from
            /// another version is read rather than rejected.
            // NOTE: `skip_serializing` would make serialising `Invalid` an error.
            #[serde(other)]
            Invalid,
        }

        impl I18nKey {
            /// Every key except [`I18nKey::Invalid`], in declaration order.
            pub const ALL: &'static [Self] = &[$(Self::$key),*];

            /// The built-in English for this key.
            #[must_use]
            pub const fn eng(self) -> &'static str {
                match self {
                    $(Self::$key => $english,)*
                    Self::Invalid => "Unknown key",
                }
            }
        }
    };
}

i18n_keys! {
    // -- menu bar ------------------------------------------------------------
    FileLabel => "File",
    EmulationLabel => "Emulation",
    ViewLabel => "View",
    ToolsLabel => "Tools",
    HelpLabel => "Help",
    OpenSettings => "Settings...",
    ConfigureGame => "Configure current game...",

    // -- the running game's properties ----------------------------------------
    GamePropertiesTitle => "Properties",
    TabCheats => "Cheats",
    NoGameRunning => "Start a game to give it settings of its own.",
    GameOwnCount => "Settings of its own: {0}",
    ResetGameSettings => "Reset per-game settings",
    UseGlobal => "Use global ({0})",
    GameValue => "This game",
    On => "on",
    Off => "off",

    // -- the settings dialog -------------------------------------------------
    SettingsTitle => "Settings",
    PageSystem => "System",
    PageEmulation => "Emulation",
    PageGeneral => "General",
    PageGraphics => "Graphics",
    PageScreens => "Screens",
    PageNetwork => "Network",
    PageAudio => "Audio",
    PageControls => "Controls",
    PageInterface => "Interface",
    PagePaths => "Paths",
    TabConsole => "Console",
    TabSdCards => "SD cards",
    TabPower => "Power",
    TabDateTime => "Date & time",
    TabNames => "Names",
    TabSpeed => "Speed",
    TabAdvanced => "Advanced",
    TabRendering => "Rendering",
    TabAppearance => "Appearance",
    TabWindow => "Window",
    CpuSection => "CPU",
    SdHomebrewSection => "Homebrew carts (DLDI)",
    SdDsiOnly => "Only a DSi has this slot; it is used when the console is set to DSi.",
    CloseButton => "Close",
    SettingsApplyLive => "Changes take effect immediately.",

    // -- the status bar's pop-ups ----------------------------------------------
    Mute => "Mute",
    Unmute => "Unmute",
    MoreSettings => "More settings...",

    // -- File menu -----------------------------------------------------------
    OpenRom => "Open ROM...",
    OpenRecent => "Open recent",
    NothingYet => "(nothing yet)",
    Clear => "Clear",
    BootFirmware => "Boot firmware",
    InsertCart => "Insert cart...",
    EjectCart => "Eject cart",
    ImportSavefile => "Import savefile",
    ExportSavefile => "Export savefile",
    SaveState => "Save state",
    LoadState => "Load state",
    UndoStateLoad => "Undo state load",
    FromFile => "File...",
    OpenDirectory => "Open instance folder",
    Quit => "Quit",

    // -- Emulation, Tools and Multiplayer menus ---------------------------------------------------------
    Pause => "Pause",
    Reset => "Reset",
    Stop => "Stop",
    FrameStep => "Frame step",
    PowerManagement => "Power management",
    DateAndTime => "Date and time",
    EnableCheats => "Enable cheats",
    SetupCheats => "Setup cheat codes",
    RomInfo => "ROM info",
    RamSearch => "RAM search",
    ManageDsiTitles => "Manage DSi titles",

    // -- Multiplayer ---------------------------------------------------------
    Multiplayer => "Multiplayer",
    LaunchInstance => "Launch new instance",
    CloseInstance => "Close second instance",
    WirelessStatus => "Wireless status",
    LanRoom => "LAN room",
    HostBind => "Host bind",
    GuestIp => "Guest IP",
    LanPlayers => "Players",
    ColName => "Name",
    ColPlayerStatus => "Status",
    PlayerHost => "Host",
    PlayerClient => "Client",
    PlayerConnecting => "Connecting",
    PlayerDisconnected => "Disconnected",
    LanMelonCompatible =>
        "melonDS's LAN mode: plays with melonDS on other machines too (UDP ports 7063 and \
        7064).",
    LanPlayerName => "Player name",
    LanMaxPlayers => "players at most, when hosting",
    LanSearch => "Search the LAN for games",
    LanNoGames => "No game found yet",
    LanJoin => "Join",
    HostLanGame => "Host LAN game",
    GuestLanGame => "Guest LAN game",
    Disconnect => "Disconnect",
    RoundTrip => "Round trip",
    Jitter => "Jitter",
    DuplicatesDropped => "Duplicates discarded",

    // -- Remote Desktop ------------------------------------------------------
    RemoteDesktop => "Remote Desktop",
    HostRemoteDesktop => "Host Remote Desktop game",
    JoinRemoteDesktop => "Join Remote Desktop game",
    StopRemoteDesktop => "End Remote Desktop session",
    RemoteDesktopExplained =>
        "Both consoles run on the host. The client can transfer cartridge saves over TCP on the same port.",
    RemoteClientOwnsNothing =>
        "The client uses its normal cartridge saves. Savestates and cheats stay on the host.",
    RemoteSaveTitle => "Remote save data",
    RemoteSaveChoose => "Choose a save for the streamed console",
    RemoteSaveTrust => "Trust this host for future automatic imports",
    RemoteSaveAsk => "Ask the host for a copy of a save…",
    RemoteSaveShare => "The client wants a copy of a save. Select a file to share it.",
    RemoteSavePending => "Waiting for the host to select a save…",
    RemoteSaveDeclined => "The host declined the save request.",
    RemoteSaveCopy => "Use local save",
    RemoteSaveFresh => "Start a new game",
    RemoteSaveRecover => "Recover the previous host session",
    RemoteSaveImport => "Automatically import on trusted hosts",
    RemoteSaveSync => "Sync changes during play",
    RemoteSaveFinal => "Sync before disconnecting",
    RemoteSaveBackups => "Backups to keep",
    RemoteSaveNow => "Sync now",
    RemoteSaveRestore => "Restore backup",
    RemoteSaveForget => "Forget trusted hosts",
    RemoteSaveFolder => "Open saves folder",
    RemoteSaveSaved => "Save synced (UTC) · {0}",
    RemoteSaveWait => "Transferring save…",
    RemoteSaveStop => "Disconnect without waiting",
    RemoteSaveWarning => "The previous session was interrupted or the save changed. Choose which copy to use.",
    RemoteSaveNoBackup => "Remote play updates your normal save. Starting fresh or importing a save can overwrite it.",
    Video => "Video",
    InputLatency => "Input latency",
    RefreshPeriod => "Refresh period (frames)",
    StreamAudio => "Stream audio",
    AudioLagLimit => "Audio lag limit (ms)",
    Port => "Port",
    RemoteDesktopSettings => "Remote Desktop settings",
    RdNetworkSettings => "Network settings...",
    RdNoInternalResolution =>
        "While playing over Remote Desktop the host draws the 3D and the pictures arrive \
        at 256x192, so the renderer and internal resolution change nothing here. 2D \
        upscaling (xBRZ) sharpens what arrives.",
    RdHideWindow => "Host: don't show the remote player's console here",
    RdHideWindowHint =>
        "Its window stays closed on this computer; its picture and sound only go to the \
        remote player. Takes effect at once.",
    RdMaxFps => "Video frames per second, at most",
    RdMaxFpsHint =>
        "Used when hosting. 60 is smoothest. 30 takes about half the bandwidth.",
    RdMaxBitrate => "Video bit rate limit (kbit/s)",
    RdMaxBitrateHint =>
        "Used when hosting. Above this the host sends fewer frames a second. Raise it if motion \
        is choppy; lower it if the connection cannot keep up.",

    // -- View menu -----------------------------------------------------------
    ScreenSize => "Screen size",
    ScreenRotation => "Screen rotation",
    ScreenGap => "Screen gap",
    ScreenLayout => "Screen layout",
    SwapScreens => "Swap screens",
    ScreenSizing => "Screen sizing",
    IntegerScaling => "Force integer scaling",
    AspectRatio => "Aspect ratio",
    TopScreen => "Top",
    BottomScreen => "Bottom",
    NewWindow => "Open new window",
    ScreenFiltering => "Screen filtering",
    ShowOsd => "Show OSD",
    ShowFps => "Show FPS",

    // -- settings pages ---------------------------------------------------------
    EmuSettings => "Emu settings",
    Preferences => "Preferences...",
    InputAndHotkeys => "Input and hotkeys",
    VideoSettings => "Video settings",
    CameraSettings => "Camera settings",
    AudioSettings => "Audio settings",
    FirmwareSettings => "Firmware settings",
    InterfaceSettings => "Interface settings",
    PathSettings => "Path settings",
    LimitFramerate => "Limit framerate",
    AudioSync => "Audio sync",
    LanguageLabel => "Language",
    LanguageSystem => "System ({0})",
    About => "About...",

    // -- Remote Desktop: session messages -------------------------------------
    RdAlreadyPending => "a Remote Desktop session is already being established",
    RdLoadCartFirst => "load a cart first — the host runs both consoles",
    InvalidAddress => "not a valid address: {0}",
    RdHostFailed => "Remote Desktop host failed: {0}",
    RdClientFailed => "Remote Desktop client failed: {0}",
    RdCannotStart => "cannot start a Remote Desktop session: {0}",
    RdRoomHosting => "Remote Desktop: hosting",
    RdRoomJoining => "Remote Desktop: joining",
    RdRoomConnected => "Remote Desktop: connected",
    RdRoomOffline => "Remote Desktop: offline",
    RdWaitingOn => "waiting for a client on {0}",
    RdConnectingTo => "connecting to {0}",
    RdWorkerStopped => "the Remote Desktop worker stopped unexpectedly",
    RdClientConnected => "Client {0} connected; listening on {1}",
    RdPlayingInstance2 => "Remote Desktop: {0} is playing instance 2",
    RdWatching => "Watching {0} from {1}",
    RdConnectedTo => "Remote Desktop: connected to {0}",
    RdNoSession => "no Remote Desktop session is running",
    RdNoSessionStatus => "No Remote Desktop session",
    RdEnded => "Remote Desktop session ended",
    RdCancelled => "Remote Desktop connection cancelled",

    // -- Remote Desktop: is the other machine ready? -------------------------
    PartnerLabel => "Partner",
    PeerReady => "Partner ready — answering in {0} ms",
    PeerSilent => "Partner not ready — no answer for {0} s",
    PeerNeverAnswered => "Partner not ready — no answer yet",
    PeerHostWaiting => "Partner not ready — waiting for someone to join on port {0}",
    PeerClientWaiting =>
        "Partner not ready — {0} is not hosting yet (asking again every half second)",
    ProbeReady => "Partner ready — {0} is hosting and waiting ({1} ms). Join will connect.",
    ProbeBusy => "Partner not ready — {0} is hosting, but already connected to someone else",
    ProbeSilent => "Partner not ready — no Remote Desktop host answers at {0}",
    ProbeBadAddress => "Partner unknown — the Guest IP box does not hold a valid address",
    PartnerExplained =>
        "This machine pings the other twice a second. Before a session it asks the Guest IP \
        whether it is hosting; during one, both ends answer each other's pings.",

    // -- LAN session messages -------------------------------------------------
    LanAlreadyPending => "a LAN connection is already being established",
    LoadCartFirst => "load a cart first",
    LanCannotStart => "cannot start LAN connection: {0}",
    LanRoomHosting => "Hosting LAN room",
    LanRoomJoining => "Joining LAN room",
    LanRoomConnected => "LAN room connected",
    LanRoomOffline => "LAN room offline",
    LanNoRoom => "No LAN room",
    LanStatusOffline => "LAN room is offline",
    LanWaitingGuest => "waiting for a LAN guest on {0}",
    LanConnectingHost => "connecting to LAN host {0}",
    LanWorkerStopped => "LAN connection worker stopped unexpectedly",
    LanNoCart => "LAN connected, but no cart is loaded",
    LanGameConnected => "LAN game connected: {0}",
    LanCheckFailed => "Connection check failed: {0}",
    LanGameFailed => "LAN game failed: {0}",

    // -- Remote Desktop: session numbers and settings -------------------------
    RdVideoValue => "{0} fps, {1} Mbit/s  ({2} tiles, {3} B in the last frame)",
    RdAudioValue => "{0} Hz, {1} Mbit/s  (was {2} at 48 kHz)",
    RdFramesSkipped => "Frames skipped",
    RdFramesSkippedValue => "{0} (skipping costs smoothness, never latency)",
    RdFrames => "Frames",
    RdFramesValue => "{0} ({1} datagrams, {2} MiB, {3} discarded)",
    RdAudioDelivered => "Audio delivered",
    RdAudioDeliveredValue => "{0} pairs, {1} dropped to stay in step",
    RdInputSamples => "Input samples",
    RdAppliesNext => "Changes apply at once. The port applies to the next session.",
    RdRefreshPeriodHint =>
        "Every tile is repainted at least this often, which is the whole of the loss \
        recovery: a dropped datagram costs a few stale tiles for this many frames and \
        nothing more. Lower recovers faster and costs bandwidth.",
    RdAudioLagHint =>
        "Audio queued past this is dropped rather than played. Sound that is queued is sound \
        that is late, and a queue that is never trimmed slides further behind the picture \
        for as long as the session lasts.",
    ResetToDefaults => "Reset to defaults",

    // -- View options -----------------------------------------------------------
    LayoutNatural => "Natural",
    LayoutVertical => "Vertical",
    LayoutHorizontal => "Horizontal",
    LayoutHybrid => "Hybrid",
    SizingEven => "Even",
    SizingEmphasizeTop => "Emphasize top",
    SizingEmphasizeBottom => "Emphasize bottom",
    SizingAuto => "Auto",
    SizingTopOnly => "Top only",
    SizingBottomOnly => "Bottom only",
    AspectNative => "4:3 (native)",
    AspectWindow => "window",

    // -- Renderers and filters ------------------------------------------------
    RendererSoftware => "Software",
    RendererCompute => "OpenGL (compute shader)",
    UpscaleNone => "None",

    // -- DS buttons -------------------------------------------------------------
    ButtonStart => "Start",
    ButtonSelect => "Select",
    DirUp => "Up",
    DirDown => "Down",
    DirLeft => "Left",
    DirRight => "Right",
    NoAudioDevice => "No audio output device.",

    // -- OSD messages: the console ----------------------------------------------
    ConsoleNote => "console {0}",
    InstanceNote => "instance {0}: {1}",
    CoreStopped => "core stopped",
    RendererNowSoftwareThreaded => "renderer: software, threaded",
    RendererNowSoftware => "renderer: software",
    RendererNowGl => "renderer: {0} at {1}x internal resolution",
    RendererFellBack => "could not create the {0} renderer; on {1} instead",
    SpeedLocked => "speed {0} (not applied: a second console is running)",
    SpeedNow => "speed {0}",
    NoCartHint => "no cart loaded — File ▸ Open ROM...",
    NoCartLoaded => "no cart loaded",
    CjkFallback => "CJK fallback: {0}",
    NoCjkFont => "No CJK font found; Japanese text will show as boxes.",
    RomLoaded => "loaded {0}",
    RomLoadFailed => "failed to load {0}: {1}",
    CartEjected => "cart ejected",
    RecentCleared => "recent list cleared",
    SecondWindowOpened => "second window opened",
    SecondWindowClosed => "second window closed",
    ResetDone => "reset",
    FirstConsoleOnly => "that command belongs to the first console",
    RemoteClientNoConsole => "this window is a Remote Desktop client — the host owns the console",

    // -- OSD messages: the second console ---------------------------------------
    NoSecondConsole => "no second console is running",
    SecondConsoleStopped => "second console stopped",
    SecondConsoleClosed => "second console closed",
    SecondConsoleLaunched => "second instance launched - both consoles share the airwaves",
    SecondConsoleStreamed =>
        "second instance launched — its picture and sound go to the remote player",
    GuestSaveDirFailed => "Cannot create the second console's folder {0}: {1}",
    GuestDirectoryConflict => "Choose a separate folder for the second console: {0}",
    DsUsername => "DS username",
    InstanceUsername => "Instance {0} DS username",
    UsernameHint => "Up to 10 UTF-16 units. Takes effect on reset or next boot. Does not rename a saved character.",
    FollowMainLanguage => "Use the first window’s language",
    RequestRom => "Request a ROM change…",
    RomRequested => "Waiting for the host to choose a ROM",
    RomRequestHost => "The client wants to change the second console’s ROM.",
    DeclineRom => "Decline",
    RomRequestDeclined => "ROM change cancelled. The current game continues.",
    GuestBootFailed => "could not boot: {0}",
    GuestRunningFrom => "running from frame {0}",
    GuestStoppedByUser => "stopped",
    GuestCrashed => "stopped: {0}",
    GuestSaveImported => "save imported; console rebooted",
    NothingToUndo => "nothing to undo",

    // -- OSD messages: saves and savestates ----------------------------------
    ImportNoCart => "import failed: no cart is running - open the ROM first, then import its save",
    ImportEmpty => "import failed: {0} is empty",
    ImportFailed => "import failed: {0}",
    Imported => "imported {0} ({1}) - console restarted",
    Exported => "exported the save to {0} ({1} bytes)",
    ExportFailed => "export failed: {0}",
    ExportNoCart => "cannot export: no cart is running. Open a ROM first",
    CannotRead => "cannot read {0}: {1}",
    DsvTrimmed => "DeSmuME .dsv: its footer was trimmed off",
    DsvUnknownFooter => "that looks like a DeSmuME save, but its footer is not one I know",
    FitNoBackup => "{0}; this cart reports no backup memory",
    FitPadded => "{0} into {1} - padded; the game may not recognise it",
    FitTruncated => "{0} into {1} - truncated; check it is this cart's save",
    StateSaved => "state saved to {0} ({1} MiB)",
    StateSaveFailed => "save state failed: {0}",
    StateLoaded => "state loaded from {0}",
    StateLoadFailed => "load state failed: {0}",
    StateLoadUndone => "state load undone",
    UndoFailed => "undo failed: {0}",
    StopReportWritten => "stop report written to {0}",

    // -- OSD messages: cheats -----------------------------------------------------
    CheatNoneSelected => "no code selected",
    CheatBadWord => "not a 32-bit hex word: {0}",
    CheatGone => "that code is no longer in the list",
    CheatSavedEmpty => "saved, but that code has no words in it",
    CheatSavedOdd => "saved, but that code has an odd number of words",
    CheatRemoved => "removed {0}",
    CheatsWritten => "cheats written to {0}",
    CheatsRead => "{0} codes read from {1}",
    NewCheat => "New cheat",
    UnnamedCheat => "Unnamed",

    // -- OSD messages: files and folders --------------------------------------
    CannotOpenDialog => "cannot open a file dialog: {0}",
    DialogAlreadyOpen => "a file dialog is already open",
    CannotCreate => "cannot create {0}: {1}",
    Opened => "opened {0}",
    CannotOpen => "cannot open {0}: {1}",
    RamSearchFound => "RAM search: {0} addresses hold {1}",
    RamSearchNarrowed => "RAM search: narrowed {0} to {1}",
    AudioPlayingOn => "Playing on {0}",
    AudioNone => "No audio output: {0}",
    ClockSet => "set to {0}",

    // -- Start screen -------------------------------------------------------------
    StartSubtitle => "Pick a game below, or open one from a file.",
    StartRomFolder => "ROM folder...",
    StartSection => "RECENT AND ROM FOLDER",
    StartEmpty => "No ROMs yet. Choose a ROM folder to list its games here.",
    PickRomFolder => "Choose the ROM folder",

    // -- File dialogs ---------------------------------------------------------------
    PickOpenRom => "Open a Nintendo DS ROM",
    FilterDsRom => "Nintendo DS ROM",
    PickImportSave => "Import a save file",
    FilterSaveFile => "save file",
    FilterSavestate => "savestate",
    PickSaveGuestState => "Save instance 2 state",
    PickLoadGuestState => "Load instance 2 state",
    PickImportGuestSave => "Import a save into instance 2",
    PickExportSave => "Export the save file",
    PickExportGuestSave => "Export instance 2's save file",
    PickOpenCheats => "Open melonDS cheats",
    FilterCheats => "melonDS cheats",
    PickDirectory => "Choose a directory",

    // -- ROM info -------------------------------------------------------------------
    InfoTitle => "Title",
    InfoGameCode => "Game code",
    InfoMakerCode => "Maker code",
    InfoRomSize => "ROM size",
    InfoFile => "File",

    // -- Emu settings / Preferences ---------------------------------------------
    LimitFramerateHint => "Off runs the core as fast as it will go.",
    AudioSyncSpeedHint =>
        "Only takes effect at 1.00x: any other speed deliberately outruns the sound card, so \
        pacing against it would cancel the speed setting out.",
    AudioSyncHint => "Pace emulation against the sound card instead of the clock.",
    ConsoleType => "Console:",
    ConsoleDs => "DS",
    ConsoleDsi => "DSi",
    ConsoleNextBoot => "Takes effect when the next cart boots; carts always boot directly.",
    DsiDspHle => "DSP HLE",
    DsiDspHleHint =>
        "Stands in for the SDK's DSP microcodes (AAC, G.711, graphics) instead of emulating \
        the DSP, as melonDS's option does: much faster.",
    DsiExternalBios => "Use dumped DSi BIOS and firmware",
    DsiExternalBiosHint =>
        "Off, the DSi runs on the free TWL BIOS and generated firmware, which boot carts \
        directly but cannot open a NAND.",
    DsiBios9 => "ARM9i BIOS",
    DsiBios7 => "ARM7i BIOS",
    DsiFirmware => "DSi firmware",
    DsiNand => "DSi NAND",
    DsiNandHint =>
        "Optional. Its key is in the dumped ARM7i BIOS. Without a NAND, what a cart reads \
        from it (DSiWare, system settings) is missing.",
    DsiSd => "SD card",
    DsiSdHint => "An image file, made and formatted if it is not there.",
    DsiSdImage => "SD image",
    DsiSdSize => "Size:",
    DsiSdSizeAuto => "Auto",
    DsiSdReadOnly => "Read-only",
    DsiSdFolderSync => "Sync with a folder",
    DsiSdFolderSyncHint =>
        "Copies the folder's files onto the card at boot, and the card's back when the \
        console goes.",
    DsiSdFolder => "Folder",
    DldiSdHint =>
        "melonDS's DLDI card: homebrew carts, and the R4, read and write it. Retail carts \
        never see it.",
    GdbSection => "GDB stub",
    EnableGdbStub => "Enable GDB stub",
    EnableGdbStubHint =>
        "Each CPU listens on its port for a GDB client, as melonDS's devtools option does. \
        Takes effect when the next cart boots, and never while the JIT is on.",
    GdbPortArm9 => "ARM9 port:",
    GdbPortArm7 => "ARM7 port:",
    GdbBreakOnStartup => "Break on startup",
    GdbBreakOnStartupHint => "The CPU waits for a client before it runs its first frame.",
    DsiFileUnset => "(not set)",
    DsiChooseFile => "Choose...",
    PickDsiFile => "Choose a console file",
    MicWhiteNoise => "Microphone: white noise",
    MicWhiteNoiseHint => "The only mic input this build has; carts wanting a breath hear static.",
    EnableJit => "JIT recompiler",
    JitFastMemory => "Fast memory",
    JitFastMemoryHint =>
        "Maps the console's memory into this process so the JIT's loads and stores skip the \
        memory map, as melonDS's option does. Turn it off to rule it out when something \
        misbehaves under the JIT.",
    EnableJitHint => "melonDS's recompiler: much faster than the interpreter, and as melonDS's own, not quite as exact.",
    EmulationSpeed => "Emulation speed",
    Speed => "Speed",
    SpeedHeld =>
        "Held at 1.00x: a second console or a LAN link is running, and both consoles have to \
        agree about time.",
    SpeedExplained =>
        "Clicking the pad's left stick steps through the same list. The console is not \
        reclocked -- what changes is how many emulated frames one repaint may run, so a \
        frame at 2x is the same frame it would have been at 1x.",
    PauseUnfocused => "Pause when the window loses focus",
    ConfirmQuit => "Ask before quitting with a cart running",
    SettingsWrittenTo => "Settings are written to:",

    // -- Video settings -----------------------------------------------------------
    Renderer3d => "3D renderer",
    NoGl =>
        "No OpenGL context: lunaris could not bind the GL entry points (or its blitter's \
        shader would not build), so only the software renderer can draw.",
    NoCompute => "This context is not OpenGL 4.3, which the compute-shader renderer needs.",
    ThreadedSoftware => "Threaded software renderer",
    ThreadedSoftwareHint =>
        "Rasterise 3D on worker threads. Faster where there are cores to spare; melonDS ships \
        it off, so this does too.",
    OpenGlOptions => "OpenGL options",
    InternalResolution => "Internal resolution",
    SelectGlForResolution => "Select an OpenGL renderer above to change the internal resolution.",
    InternalResolutionExplained =>
        "This rasterises the 3D geometry itself at the higher resolution, so it adds real \
        detail — unlike Display scale below, which magnifies the finished picture.",
    BetterPolygons => "Better polygons",
    BetterPolygonsHint =>
        "Improved polygon splitting. Closes the seams upscaling opens in some geometry, for \
        some speed. Regular OpenGL renderer only.",
    HiresCoordinates => "High-resolution coordinates",
    HiresCoordinatesHint =>
        "Keep the extra vertex precision upscaling makes visible instead of rounding to the \
        DS's own grid. Compute-shader renderer only.",
    GlDisplay => "GL display",
    GlDisplayHint =>
        "Always on: this front end composites through egui's OpenGL painter whichever \
        renderer the core draws with, so there is nothing to turn off.",
    Upscaling2d => "2D upscaling",
    Factor => "Factor",
    XbrzExplained =>
        "xBRZ redraws the picture edge by edge, which is what smooths sprites and text rather \
        than blurring them. It is the only setting here that improves a 2D layer — those are \
        built from tiles at 256x192 whatever the renderer does, so the internal resolution \
        above cannot touch them.",
    XbrzSoftwareRoute =>
        "Software renderer: filtered on the CPU at {0}x, once per screen per frame.",
    XbrzGlRoute =>
        "OpenGL renderer: the same filter, at the same 256x192, on the same CPU — the 2D \
        content is read back off the GPU at the DS's own size, filtered, and shown wherever \
        the picture came from the 2D engine. The 3D never makes the trip and keeps every \
        pixel the internal resolution above drew. So both settings apply at once and neither \
        is capped by the other.",
    XbrzGlCost =>
        "Costs one {0} readback per screen per frame, and {0} pixels through xBRZ — the same \
        work the software renderer already does.",
    DisplayScale => "Display scale",
    FixedScale => "Draw at a fixed scale",
    Scale => "Scale",
    EachScreenDrawnAt => "Each screen drawn at {0} x {1} pixels.",
    LargerCrops => "Larger than the window simply crops; the layout still centres it.",
    FittingWindow => "Fitting to the window (use Screen filtering to choose how it is sampled).",
    Display => "Display",
    VsyncHint =>
        "Takes effect the next time lunaris starts: the surface's present mode is fixed when \
        the window is created.",
    ScreenFilteringHint => "Smooth the picture when scaled, instead of square pixels.",
    Compositing => "Compositing",
    RenderFrames => "Render frames",
    RenderFramesHint =>
        "Off, the console keeps running but stops composing a picture. Emulation is \
        unaffected -- melonDS documents it as bit-identical either way -- so this only makes \
        the window go still.",
    SkipHiddenScreens => "Skip screens the layout hides",
    SkipHiddenScreensHint =>
        "In the Top only / Bottom only sizings, tell the core not to compose the screen \
        nobody is looking at. Most of the 2D renderer's work, saved.",

    // -- Audio settings -----------------------------------------------------------
    Volume => "Volume",
    VolumeBoost => "Above 100% is a boost; loud passages may clip.",
    SourceRate => "Source rate: {0} Hz (the core's SPU output; fixed by the core)",

    // -- Input and hotkeys --------------------------------------------------------
    Keyboard => "Keyboard",
    Controller => "Controller",
    PressKey => "press...",
    RebindHint => "Click, then hold one input or several together and let go. Right-click removes.",
    RemoveBinding => "Remove",
    AddBinding => "Add an input: hold one, or several together, and let go",
    Touch => "Touch",
    TouchHow => "click the bottom screen",
    WaitingForPress => "Hold the input, or several together, then let go. Escape cancels.",
    Controllers => "Controllers",
    NoControllers => "None connected. A pad is picked up as soon as it is plugged in.",
    StickExplained =>
        "Each button takes as many inputs as you like, from the keyboard or a controller; stick \
        directions are bound like buttons, and out of the box the left stick is the D-pad. \
        Inputs held together make a chord, and a held chord does not also press the chords \
        inside it. Keyboard and controller are merged, so either works at any time, unless \
        switched off above.",
    InputDevices => "Devices",
    UseKeyboard => "Use the keyboard",
    UseController => "Use a controller",
    PadNone => "None",
    PadAuto => "Automatic: controller #{0} ({1})",
    PadNoneConnected => "none connected",
    NotConnected => "{0} (not connected)",
    Redetect => "Detect again",
    NoControllerSupport => "No controller support on this system: {0}",
    ButtonsSection => "Buttons",
    Presets => "Presets",
    PresetChoose => "Apply a preset...",
    PresetMelonds => "melonDS defaults",
    PresetWasd => "Keyboard: WASD and IJKL",
    PresetPadLabels => "Controller: by the letters on an Xbox pad",
    PresetName => "Name",
    SavePreset => "Save current as preset",
    DeletePreset => "Delete",

    // -- Settings sections ----------------------------------------------------------
    NamesSection => "Names",
    PacingSection => "Pacing",
    ConsoleSection => "Console",
    WindowSection => "Window",
    AudioOutputSection => "Output",
    AudioDevice => "Device",
    AudioDefaultDevice => "System default",
    AudioOffChoice => "Off (no sound)",
    AudioOff => "sound is off for this console",
    Refresh => "Refresh",
    Microphone => "Microphone",

    // -- Window titles ----------------------------------------------------------
    CheatCodesTitle => "Cheat codes",
    CrashTitle => "Why the console stopped",
    PreferencesTitle => "Preferences",
    AboutTitle => "About lunaris",
    InstanceTitle => "lunaris - instance {0}",
    SecondViewTitle => "lunaris - second view",

    // -- Power / Date and time / ROM info / Stop report ---------------------------
    NoCartRunning => "No cart running.",
    LidClosed => "Lid closed",
    LidExplained => "Closing the lid raises the lid IRQ, which is how a cart is told to sleep.",
    BatteryLevel => "Battery level",
    BatteryOkay => "Okay",
    BatteryLow => "Low",
    BatteryCharging => "Charging",
    DsiBatteryExplained =>
        "What the DSi's power chip reports. Almost empty warns the way a real DSi does.",
    BatteryExplained =>
        "What SPI's power-management chip reports; \"Low\" is what a cart's low-battery \
        warning reads.",
    NothingStopped => "Nothing has stopped this session.",
    Copy => "Copy",
    AlsoWrittenTo => "Also written to {0}",
    ReportStaysEnglish =>
        "The report below is a diagnostic for bug reports, and stays in English.",
    ClockExplained => "The DS clock is set at boot and runs on emulated time from there.",
    Year => "Year",
    Month => "Month",
    Day => "Day",
    Hour => "Hour",
    Minute => "Minute",
    Second => "Second",
    Apply => "Apply",
    NowUtc => "Now (UTC)",

    // -- Interface settings / About ---------------------------------------------
    FontHint =>
        "egui's own fonts are Latin-only, so a system font is borrowed for Japanese, Chinese \
        and Korean. Set MELON_EGUI_FONT to a .ttf/.otf/.ttc to choose a different one.",
    DarkTheme => "Dark theme",
    UiScale => "UI scale",
    ApplyUiScale => "Apply UI scale",
    WindowOpacity => "Window opacity",
    WindowOpacityHint =>
        "How much of the desktop shows through the window's background. The DS screens stay \
        opaque.",
    WriteTemplates => "Write custom.json",
    WriteTemplatesHint =>
        "Writes locales/custom.json beside the executable, every string in English. Translate \
        it, press Reload, and pick it from the list.",
    ReloadLocales => "Reload",
    ReloadLocalesHint => "Read the files in locales/ again, to pick up a new or edited translation.",
    LocaleMissing => "Translation {0} is not in {1}; showing English.",
    LocaleUnreadable => "A translation was left out: {0}",
    Wrote => "wrote {0}",
    TranslationCoverage => "{0} of {1} strings are translated; the rest show in English.",
    Version => "version {0}",
    AboutText => "A Nintendo DS emulator: melonDS's core ported to Rust, with an egui front end.",
    License => "GPL-3.0-or-later, as is the melonDS core it is ported from.",

    // -- Path settings --------------------------------------------------------------
    PathsExplained =>
        "Empty means \"beside the ROM\". By default each console keeps its own files under \
        instances/instanceN/, which is where lunaris keeps its.",
    BesideRom => "(beside the ROM)",
    PathReset => "Reset",
    SaveFiles => "Save files",
    Savestates => "Savestates",
    ChooseSaveFolder => "Choose save files...",
    ChooseStateFolder => "Choose savestates...",
    PerInstanceDirs => "Per-instance directories",
    PerInstanceExplained =>
        "Each console gets saves/, states/, cheats/ and its own settings.json. Instance 2 is \
        the console Multiplayer ▸ Launch new instance opens.",
    OpenInstancesFolder => "Open the instances folder",
    PathsNextCart => "These take effect for the next cart loaded.",

    // -- RAM search ---------------------------------------------------------------------
    SearchValue => "Value:",
    FirstScan => "First scan",
    Narrow => "Narrow",
    NotANumber => "not a number",
    MatchingAddresses => "{0} matching addresses",
    First200Shown => "(first 200 shown — narrow the search to see fewer)",
    Bits8 => "8-bit",
    Bits16 => "16-bit",
    Bits32 => "32-bit",

    // -- Cheat codes ----------------------------------------------------------------------
    EnableCheatsHint =>
        "Off hands the console an empty list, so the codes cost nothing at all rather than \
        merely doing nothing.",
    OpenMch => "Open .mch...",
    CheatFile => "File: {0}",
    CheatsNoCart => "No cart running; codes load with one.",
    AddCheat => "Add cheat",
    AddCheatHint => "Adds an empty, disabled code and opens it in the editor.",
    Delete => "Delete",
    DeleteCheatHint => "Removes the selected code, and writes the list to the cart's .mch.",
    Save => "Save",
    SaveCheatHint =>
        "Writes the editor back into the selected code, and the whole list to the cart's \
        .mch.",
    AvailableCheats => "Available cheats:",
    CheatName => "Name",
    CheatType => "Type",
    CheatOddWords => "This code has an odd number of words.",
    NoCheats => "No codes. Add one, or read a melonDS .mch file.",
    CheatListHint =>
        "Click a row to edit it. Hold it for a moment to pick it up, then drop it on another \
        row to reorder — the new order is saved as it lands.",
    CheatNameLabel => "Name:",
    CheatNotesLabel => "Notes:",
    CheatNotesHint => "What this code does, and where it came from.",
    CheatCodeLabel => "Code:",
    SelectCheatHint => "Select a code on the left, or press Add cheat.",

    // -- Wireless status --------------------------------------------------------------
    Status => "Status",
    InstanceRunning => "Instance {0}: running, frame {1}",
    NoSecondConsoleHint => "No second console. Multiplayer ▸ Launch new instance.",
    NobodyOnAir =>
        "No console is on the air yet. A cart only joins when it opens its wireless menu, so \
        this stays empty until then.",
    OnAirNoCmd =>
        "{0} console(s) on the air, {1} frames exchanged, but no CMD frame has been sent.",
    OnAirNoCmdExplained =>
        "Beacons and the association handshake are ordinary frames; local play only begins \
        when the host starts an MP round with a CMD. This is the exact point lunaris does \
        not get past.",
    RoundsRunning => "MP rounds are running: {0} CMD, {1} replies, {2} ACK.",
    NoClientAnswered => "The host is asking but no client has answered.",
    PerConsole => "Per console",
    ColOnAir => "on air",
    ColWifiClock => "wifi clock",
    ColSentPkt => "sent pkt",
    ColReply => "reply",
    ColRecvPkt => "recv pkt",
    ColRecvCmd => "recv CMD",
    ColRecvReply => "recv reply",
    ColStale => "stale",
    ColAidMask => "AID mask",
    Yes => "yes",
    No => "no",
    PerConsoleExplained =>
        "\"stale\" counts replies discarded for arriving outside the host's round, and \"AID \
        mask\" is what the last reply collection returned - a host asking and getting 0000 \
        is a host nobody answered.",
    Traffic => "Traffic",
    KindPacket => "packet",
    TrafficLine => "inst {0}  t={1} {2} {3} bytes",
    Wireless => "Wireless",

    // -- OSD ----------------------------------------------------------------------------
    OsdPaused => "[paused]",
    OsdRenderingOff => "[rendering off]",

    // -- status bar -----------------------------------------------------------
    StatusRunning => "Running · Pause",
    StatusPaused => "Paused · Resume",
    StatusIdle => "Idle",
    StatusRemoteScreen => "Remote Desktop",
    StatusNoGame => "No game · Open ROM...",
    StatusUnlimited => "unlimited",
    StatusMuted => "muted",
    StatusMicOff => "mic off",
    StatusMicLevel => "mic {0}%",
    StatusXbrzOff => "xBRZ off",
    StatusRemoteWaiting => "⇄ Remote: waiting for a client",
    StatusRemoteConnecting => "⇄ Remote: connecting...",
    StatusRemoteClient => "⇄ Remote: client {0}",
    StatusRemoteHost => "⇄ Remote: host {0}",

    // -- shared words --------------------------------------------------------
    DsSlot => "DS slot",
    GbaSlot => "GBA slot",
    None => "(none)",
    InsertRomCart => "Insert ROM cart...",
    InsertAddonCart => "Insert add-on cart",
    NotAvailableYet => "Not available yet.",

    // -- errors --------------------------------------------------------------
    // Written in English where they happen: on a worker thread, in another
    // crate, or on the other machine. `I18nMap::message` finds them by this
    // text, so it has to be the very text written there.
    ErrCannotReadRom => "cannot read ROM: {0}",
    ErrCannotReadSave => "cannot read save {0}: {1}",
    ErrCannotReadFile => "cannot read {0}: {1}",
    ErrCannotWriteFile => "cannot write {0}: {1}",
    ErrCartRejected => "cart rejected: {0}",
    ErrCartNotRom => "cart rejected (not a parseable NDS ROM)",
    ErrStateFailed => "savestate failed",
    ErrNoSaveMemory => "this cart has no save memory",
    ErrStopped => "stopped",
    ErrStopUnknown => "stopped for no stated reason",
    ErrStopExternal => "was stopped from outside",
    ErrStopGbaMode => "asked for GBA mode, which is not emulated",
    ErrStopException => "crashed: the ARM9 took an exception with its vectors in non-executable memory",
    ErrStopPowerOff => "powered itself off",
    ErrStopOther => "stopped for a reason this build does not know",
    ErrPortBusy => "UDP port {0} is busy",
    ErrLanNoAnswer => "no LAN game answered at {0}",
    ErrLocaleNotFile => "{0} is not a translation file: {1}",
    ErrLocaleExists => "{0} already exists; it was left as it is",
    ErrAudioStartStream => "cannot start audio stream: {0}",
    ErrAudioStartThread => "cannot start audio thread: {0}",
    ErrAudioThreadStopped => "audio thread stopped",
    ErrAudioNoDevice => "no audio output device",
    ErrAudioNoSuchDevice => "no audio output device called {0}",
    ErrAudioCannotList => "cannot list audio devices: {0}",
    ErrAudioNoConfig => "no output config: {0}",
    ErrAudioFormat => "unsupported sample format {0}",
    ErrAudioOpenStream => "cannot open audio stream: {0}",
    ErrTcpFailed => "Remote Desktop (TCP): {0}",
    ErrCancelled => "cancelled",
    ErrCannotStartThread => "cannot start {0}: {1}",
    ErrSaveWorkerStopped => "remote save worker stopped",
    ErrSessionClosed => "session closed",
    ErrSessionEnded => "the session ended",
    ErrSessionUnavailable => "session unavailable",
    ErrHostEnded => "host ended the session",
    ErrHostNoAnswer => "the host did not answer",
    ErrSaveTooLarge => "save too large",
    ErrSaveSize => "wrong save size for {0}: expected {1} bytes, received {2}",
    ErrImportChecksum => "import checksum mismatch",
    ErrRecoveryChecksum => "recovery checksum mismatch",
    ErrSaveChecksum => "save checksum mismatch",
    ErrFinalSyncOff => "final sync disabled; recovery retained on host",
    ErrLocalSaveChanged => "local save changed during remote play",
    ErrNoSaveSelected => "no save selected",
    ErrNoRomSelected => "no ROM selected",
    ErrNoGameSelected => "no game selected",
    ErrNoGame => "no game",
    ErrNoRecovery => "no recovery",
    ErrRecoveryChanged => "recovery changed",
    ErrNoWirelessSeat => "no wireless seat",
    ErrNoSessionDirectory => "no session directory",
    ErrMissingParent => "missing parent",
    ErrInvalidOperation => "invalid remote save operation",
    ErrInvalidGameInfo => "invalid remote game information",
    ErrInvalidIdentity => "invalid remote identity",
    ErrIdentityLength => "invalid identity length",
    ErrHandshake => "oversized handshake",
    ErrMissingPeerKey => "missing peer key",
    ErrBadHeader => "bad control header",
    ErrShortPacket => "short save packet",
    ErrUnknownRequest => "unknown request",
    AllFiles => "all files",
    HostKey => "Host SHA-256: {0}…",
}

/// The errors [`super::I18nMap::message`] looks for, in the order they are
/// tried: a more specific text comes before a general one.
pub(super) const ERRORS: &[I18nKey] = &[
    I18nKey::ErrCannotReadRom,
    I18nKey::ErrCannotReadSave,
    I18nKey::ErrCannotReadFile,
    I18nKey::ErrCannotWriteFile,
    I18nKey::ErrCartRejected,
    I18nKey::ErrCartNotRom,
    I18nKey::ErrStateFailed,
    I18nKey::ErrNoSaveMemory,
    I18nKey::ErrStopped,
    I18nKey::ErrStopUnknown,
    I18nKey::ErrStopExternal,
    I18nKey::ErrStopGbaMode,
    I18nKey::ErrStopException,
    I18nKey::ErrStopPowerOff,
    I18nKey::ErrStopOther,
    I18nKey::ErrPortBusy,
    I18nKey::ErrLanNoAnswer,
    I18nKey::ErrLocaleNotFile,
    I18nKey::ErrLocaleExists,
    I18nKey::ErrAudioStartStream,
    I18nKey::ErrAudioStartThread,
    I18nKey::ErrAudioThreadStopped,
    I18nKey::ErrAudioNoDevice,
    I18nKey::ErrAudioNoSuchDevice,
    I18nKey::ErrAudioCannotList,
    I18nKey::ErrAudioNoConfig,
    I18nKey::ErrAudioFormat,
    I18nKey::ErrAudioOpenStream,
    I18nKey::ErrTcpFailed,
    I18nKey::ErrCancelled,
    I18nKey::ErrCannotStartThread,
    I18nKey::ErrSaveWorkerStopped,
    I18nKey::ErrSessionClosed,
    I18nKey::ErrSessionEnded,
    I18nKey::ErrSessionUnavailable,
    I18nKey::ErrHostEnded,
    I18nKey::ErrHostNoAnswer,
    I18nKey::ErrSaveTooLarge,
    I18nKey::ErrSaveSize,
    I18nKey::ErrImportChecksum,
    I18nKey::ErrRecoveryChecksum,
    I18nKey::ErrSaveChecksum,
    I18nKey::ErrFinalSyncOff,
    I18nKey::ErrLocalSaveChanged,
    I18nKey::ErrNoSaveSelected,
    I18nKey::ErrNoRomSelected,
    I18nKey::ErrNoGameSelected,
    I18nKey::ErrNoGame,
    I18nKey::ErrNoRecovery,
    I18nKey::ErrRecoveryChanged,
    I18nKey::ErrNoWirelessSeat,
    I18nKey::ErrNoSessionDirectory,
    I18nKey::ErrMissingParent,
    I18nKey::ErrInvalidOperation,
    I18nKey::ErrInvalidGameInfo,
    I18nKey::ErrInvalidIdentity,
    I18nKey::ErrIdentityLength,
    I18nKey::ErrHandshake,
    I18nKey::ErrMissingPeerKey,
    I18nKey::ErrBadHeader,
    I18nKey::ErrShortPacket,
    I18nKey::ErrUnknownRequest,
];
