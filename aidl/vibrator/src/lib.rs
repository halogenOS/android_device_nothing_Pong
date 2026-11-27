// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! Vibrator HAL of the Nothing Phone (2). It plays the effects requested by the system as
//! prebaked patterns of `libaacvibrator`, through the [`Haptics`] the service hands in.

#![forbid(unsafe_code)]

mod amplitude;
mod burst;
mod completion;
mod controller;
mod effect;
mod haptics;
#[cfg(test)]
mod recorded_haptics;
mod service;

pub use amplitude::Level;
pub use effect::Prebaked;
pub use haptics::{Haptics, HapticsError, PlayTime, Timeout};
pub use service::{register, RegisterError};
