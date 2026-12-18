//! Local wireless between consoles in one process.
//!
//! The LAN transport between machines is melonDS's own, ported in
//! `melon_net` (`crates/net`); this crate keeps the shared airwaves that
//! lunaris's "Launch new instance" and the Remote Desktop pair run on.

/// Two consoles in one process on shared airwaves (lunaris's
/// "Launch new instance", and the pair Remote Desktop streams from).
pub mod mp;
