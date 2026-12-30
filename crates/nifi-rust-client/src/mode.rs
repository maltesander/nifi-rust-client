//! Client and DTO types of the active mode.
//!
//! Static and dynamic mode are never compiled together, so helpers that work
//! the same in both are written once against these names.

#[cfg(not(feature = "dynamic"))]
pub(crate) use crate::{NifiClient as Client, types};

#[cfg(feature = "dynamic")]
pub(crate) use crate::dynamic::{DynamicClient as Client, types};
