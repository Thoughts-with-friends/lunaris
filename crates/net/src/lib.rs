//! Port of melonDS's `src/net`: the interfaces that carry local wireless
//! between consoles.
//!
//! | melonDS            | here                |
//! |--------------------|---------------------|
//! | `MPInterface.h`    | [`mp_interface`]    |
//! | `LAN.cpp`          | [`lan`]             |

pub mod lan;
mod logging;
pub mod mp_interface;

pub use lan::Lan;
pub use mp_interface::{MpInterface, MpInterfaceType, MpPacketHeader};
