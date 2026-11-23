// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! Camera HAL module of Pong around the HAL of the vendor. While a back camera is open, the vendor
//! HAL reports the torch of every back camera as not available. Once the camera closes, the vendor
//! HAL reports only the physical cameras as available again. cameraserver reports only the camera
//! that was open. The torch of a logical camera that was not open is then not available until the
//! next boot. This module reports such a logical camera as available once every physical camera
//! that makes up the logical camera is available.

#![deny(
    clippy::all,
    clippy::pedantic,
    clippy::undocumented_unsafe_blocks,
    clippy::let_underscore_must_use,
    unsafe_op_in_unsafe_fn,
    unused_results
)]

mod metadata;
mod module;
mod torch;
mod vendor;
