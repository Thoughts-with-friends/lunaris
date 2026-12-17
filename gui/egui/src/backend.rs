//! Names that identify this program and its core.

/// Window title and app id.
pub const APP_NAME: &str = "lunaris";

/// Savestate slot extension prefix (`<rom>.lcN`). `.lnN` was the previous
/// core's, `.mlN` that of the front end on melonDS itself.
pub const STATE_EXT: &str = "lc";

/// Extension of slot 1, for file dialog filters.
pub const STATE_EXT1: &str = "lc1";

/// Status bar chip naming the core.
pub const CORE_CHIP: &str = "⚙ Lunaris";
