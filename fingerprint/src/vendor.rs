// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The messages that the Goodix module sends through its notify callback, decoded by the adapter
//! from the `fingerprint_msg_t` of `fingerprint.h`.

use crate::auth_token::LegacyAuthToken;

/// A template of the Goodix module, the `fingerprint_finger_id_t` of `fingerprint.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finger {
    /// The group, which the service sets to the user id.
    pub group: u32,
    /// The template id, which is 0 when the message is not about a stored template.
    pub id: u32,
}

/// A `fingerprint_error_t`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VendorError {
    /// `FINGERPRINT_ERROR_HW_UNAVAILABLE`.
    HwUnavailable,
    /// `FINGERPRINT_ERROR_UNABLE_TO_PROCESS`.
    UnableToProcess,
    /// `FINGERPRINT_ERROR_TIMEOUT`.
    Timeout,
    /// `FINGERPRINT_ERROR_NO_SPACE`.
    NoSpace,
    /// `FINGERPRINT_ERROR_CANCELED`.
    Canceled,
    /// `FINGERPRINT_ERROR_UNABLE_TO_REMOVE`.
    UnableToRemove,
    /// `FINGERPRINT_ERROR_LOCKOUT`, with the code itself.
    Lockout(i32),
    /// A code from `FINGERPRINT_ERROR_VENDOR_BASE` on, as its distance from the base.
    Vendor(i32),
    /// A code that `fingerprint.h` does not define.
    Unknown(i32),
}

/// A `fingerprint_acquired_info_t`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VendorAcquired {
    /// `FINGERPRINT_ACQUIRED_GOOD`.
    Good,
    /// `FINGERPRINT_ACQUIRED_PARTIAL`.
    Partial,
    /// `FINGERPRINT_ACQUIRED_INSUFFICIENT`.
    Insufficient,
    /// `FINGERPRINT_ACQUIRED_IMAGER_DIRTY`.
    ImagerDirty,
    /// `FINGERPRINT_ACQUIRED_TOO_SLOW`.
    TooSlow,
    /// `FINGERPRINT_ACQUIRED_TOO_FAST`.
    TooFast,
    /// A code from `FINGERPRINT_ACQUIRED_VENDOR_BASE` on, as its distance from the base.
    Vendor(i32),
    /// A code below the vendor base without its own framework value,
    /// `FINGERPRINT_ACQUIRED_DETECTED` included.
    Unknown(i32),
}

/// A message from the Goodix module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VendorMessage {
    /// `FINGERPRINT_ERROR`.
    Error(VendorError),
    /// `FINGERPRINT_ACQUIRED`.
    Acquired(VendorAcquired),
    /// `FINGERPRINT_TEMPLATE_ENROLLING`.
    Enrolling {
        /// The template being enrolled.
        finger: Finger,
        /// The samples still needed, 0 once the template is complete.
        samples_remaining: u32,
    },
    /// `FINGERPRINT_TEMPLATE_REMOVED`.
    Removed {
        /// The template removed.
        finger: Finger,
        /// The templates still to be removed by the request.
        remaining_templates: u32,
    },
    /// `FINGERPRINT_AUTHENTICATED`.
    Authenticated {
        /// The template that matched, with id 0 if none matched.
        finger: Finger,
        /// The token proving the match.
        token: LegacyAuthToken,
    },
    /// `FINGERPRINT_TEMPLATE_ENUMERATING`.
    Enumerating {
        /// The template reported.
        finger: Finger,
        /// The templates still to be reported.
        remaining_templates: u32,
    },
}
