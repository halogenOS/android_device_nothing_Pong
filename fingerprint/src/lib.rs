// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! Fingerprint HAL for the Nothing Phone (2). One session loop drives the legacy fingerprint
//! module from the vendor through the [`FingerprintDevice`] that the service passes in, and waits
//! for the FOD brightness of the panel before a touch starts a capture.

#![forbid(unsafe_code)]

mod auth_token;
mod device;
mod event;
mod fod;
mod inbox;
mod lockout;
mod service;
mod session;
mod vendor;

pub use auth_token::{LegacyAuthToken, HMAC_LEN};
pub use device::{DeviceError, DeviceOperation, DeviceResult, ExtCommand, FingerprintDevice};
pub use event::{FrameworkAcquired, FrameworkError};
pub use inbox::{Inbox, LoopStopped, VendorMessageSender};
pub use service::{register, RegisterError};
pub use vendor::{Finger, VendorAcquired, VendorError, VendorMessage};
