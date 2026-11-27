// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The legacy fingerprint module from the vendor, as the service calls it.

use std::{ffi::CStr, fmt, num::NonZeroI32};

use crate::auth_token::LegacyAuthToken;

/// A call to the Goodix module that can fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceOperation {
    /// `set_active_group`.
    SetActiveGroup,
    /// `enroll`.
    Enroll,
    /// `post_enroll`.
    PostEnroll,
    /// `cancel`.
    Cancel,
    /// `enumerate`.
    Enumerate,
    /// `remove`.
    Remove,
    /// `authenticate`.
    Authenticate,
    /// `goodixExtCmd`.
    ExtCommand,
}

/// A call to the Goodix module that returned a nonzero status, generally a negative error number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{operation} failed: {status}")]
pub struct DeviceError {
    /// The call that failed.
    pub operation: DeviceOperation,
    /// The status the Goodix module returned.
    pub status: NonZeroI32,
}

/// The result of a call to the Goodix module.
pub type DeviceResult = Result<(), DeviceError>;

impl DeviceOperation {
    /// The result of this call for the `status` the Goodix module returned, where 0 is success.
    ///
    /// # Errors
    ///
    /// A [`DeviceError`] for a nonzero `status`.
    pub fn result(self, status: i32) -> DeviceResult {
        NonZeroI32::new(status)
            .map_or(Ok(()), |status| Err(DeviceError { operation: self, status }))
    }
}

impl fmt::Display for DeviceOperation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::SetActiveGroup => "set_active_group",
            Self::Enroll => "enroll",
            Self::PostEnroll => "post_enroll",
            Self::Cancel => "cancel",
            Self::Enumerate => "enumerate",
            Self::Remove => "remove",
            Self::Authenticate => "authenticate",
            Self::ExtCommand => "goodixExtCmd",
        })
    }
}

/// A `goodixExtCmd` command for the touch that the capture waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtCommand {
    /// The panel shows the FOD brightness under the finger, so the capture can start.
    FingerDown,
    /// The finger left the sensor or the operation ended.
    FingerUp,
}

/// The legacy fingerprint module from the vendor, the `fingerprint_device_t` of `fingerprint.h`
/// with the `goodixExtCmd` extension from `Goodix`.
///
/// The module reports the progress of its operations as [`crate::VendorMessage`]s through the
/// [`crate::VendorMessageSender`] it was opened with.
pub trait FingerprintDevice: Send + 'static {
    /// Restricts the module to the templates of `group`, stored in `store_path`.
    ///
    /// # Errors
    ///
    /// The status of the module, if it cannot switch to the group.
    fn set_active_group(&mut self, group: u32, store_path: &CStr) -> DeviceResult;

    /// Starts an enrollment transaction and returns its challenge, or 0 on failure.
    fn pre_enroll(&mut self) -> u64;

    /// Starts collecting a template for `group`, which ends after `timeout_secs` seconds.
    ///
    /// # Errors
    ///
    /// The status of the module, if the enrollment cannot start.
    fn enroll(&mut self, token: &LegacyAuthToken, group: u32, timeout_secs: u32) -> DeviceResult;

    /// Ends the enrollment transaction and invalidates its challenge.
    ///
    /// # Errors
    ///
    /// The status of the module, if it rejects the request.
    fn post_enroll(&mut self) -> DeviceResult;

    /// The token of the current set of templates, or 0 on failure.
    fn authenticator_id(&mut self) -> u64;

    /// Cancels the running enrollment or authentication.
    ///
    /// # Errors
    ///
    /// The status of the module, if it rejects the request.
    fn cancel(&mut self) -> DeviceResult;

    /// Starts reporting every template of the active group.
    ///
    /// # Errors
    ///
    /// The status of the module, if it rejects the request.
    fn enumerate(&mut self) -> DeviceResult;

    /// Deletes template `finger` of `group`, or every template of the group for finger 0.
    ///
    /// # Errors
    ///
    /// The status of the module, if it cannot delete the templates.
    fn remove(&mut self, group: u32, finger: u32) -> DeviceResult;

    /// Starts authenticating operation `operation_id` against the templates of `group`.
    ///
    /// # Errors
    ///
    /// The status of the module, if the authentication cannot start.
    fn authenticate(&mut self, operation_id: u64, group: u32) -> DeviceResult;

    /// Sends `command` through `goodixExtCmd`.
    ///
    /// # Errors
    ///
    /// The status of the module, if it rejects the command.
    fn send_ext_command(&mut self, command: ExtCommand) -> DeviceResult;
}
