//! Linux host library for ATK A9-family mice.
//!
//! The crate is split into:
//!
//! * [`protocol`] — pure codec for the ATK BITMOUSE frames.
//! * [`model`] — CID/MID → model and sensor limits.
//! * [`discovery`] — sysfs/HID-descriptor interface discovery.
//! * [`device`] — `/dev/hidraw` transport and high-level operations.
//!
//! Nothing here requires root; access depends on the usual hidraw udev rules.

pub mod device;
pub mod discovery;
pub mod model;
pub mod protocol;

pub use device::{Device, Error, Identity, Result, Snapshot};
pub use discovery::{enumerate, DiscoveredDevice};
pub use model::{Model, SensorSpec};
pub use protocol::{
    DpiBlock, DpiStage, KeyAction, MouseButton, ScrollDirection, MOD_ALT, MOD_CTRL, MOD_SHIFT,
    MOD_WIN,
};
