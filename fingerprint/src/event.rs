// SPDX-FileCopyrightText: 2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The messages from the Goodix module and the calls to the framework that they lead to.

use std::mem;

use android_hardware_biometrics_fingerprint::aidl::android::hardware::biometrics::fingerprint::{
    AcquiredInfo::AcquiredInfo, Error::Error,
};
use android_hardware_keymaster::aidl::android::hardware::keymaster::HardwareAuthToken::HardwareAuthToken;

use crate::vendor::{VendorAcquired, VendorError, VendorMessage};

/// An `Error` for the framework with its vendor code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameworkError {
    /// The error.
    pub error: Error,
    /// The vendor code that goes with [`Error::VENDOR`], 0 otherwise.
    pub vendor_code: i32,
}

/// An `AcquiredInfo` for the framework with its vendor code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameworkAcquired {
    /// The acquired info.
    pub info: AcquiredInfo,
    /// The vendor code that goes with [`AcquiredInfo::VENDOR`], 0 otherwise.
    pub vendor_code: i32,
}

/// What a message from the Goodix module means for the open session.
#[derive(Debug)]
pub enum Reaction {
    /// The module ended the operation with this error.
    Error(FrameworkError),
    /// The module reports the state of the capture.
    Acquired(FrameworkAcquired),
    /// The module reports a vendor capture state. Forwarding it would make the framework turn
    /// the illumination off before the capture ends.
    VendorAcquired {
        /// The distance from `FINGERPRINT_ACQUIRED_VENDOR_BASE`.
        vendor_code: i32,
    },
    /// The module took a sample of template `enrollment_id`, with `remaining` samples to go.
    EnrollmentProgress {
        /// The template being enrolled.
        enrollment_id: i32,
        /// The samples still needed.
        remaining: i32,
    },
    /// The module removed templates.
    EnrollmentsRemoved(Vec<i32>),
    /// The module matched template `enrollment_id`.
    AuthenticationSucceeded {
        /// The template that matched.
        enrollment_id: i32,
        /// The token proving the match.
        token: HardwareAuthToken,
    },
    /// The module found no matching template.
    AuthenticationFailed,
    /// The module reported every template of the active group.
    EnrollmentsEnumerated(Vec<i32>),
}

/// The templates reported by the running enumeration. The service keeps one for the life of the
/// process.
#[derive(Debug, Default)]
pub struct Enumeration {
    enrollment_ids: Vec<i32>,
}

impl VendorMessage {
    /// What this message means, or `None` while an enumeration still reports templates.
    pub fn reaction(self, enumeration: &mut Enumeration) -> Option<Reaction> {
        match self {
            Self::Error(error) => Some(Reaction::Error(FrameworkError::from(error))),
            Self::Acquired(VendorAcquired::Vendor(vendor_code)) => {
                Some(Reaction::VendorAcquired { vendor_code })
            }
            Self::Acquired(acquired) => Some(Reaction::Acquired(FrameworkAcquired::from(acquired))),
            Self::Enrolling { finger, samples_remaining } => Some(Reaction::EnrollmentProgress {
                enrollment_id: finger.id.cast_signed(),
                remaining: samples_remaining.cast_signed(),
            }),
            Self::Removed { finger, .. } => {
                Some(Reaction::EnrollmentsRemoved(vec![finger.id.cast_signed()]))
            }
            Self::Authenticated { finger, token } => Some(match finger.id {
                0 => Reaction::AuthenticationFailed,
                id => Reaction::AuthenticationSucceeded {
                    enrollment_id: id.cast_signed(),
                    token: HardwareAuthToken::from(&token),
                },
            }),
            Self::Enumerating { finger, remaining_templates } => {
                enumeration.enrollment_ids.push(finger.id.cast_signed());
                (remaining_templates == 0).then(|| {
                    Reaction::EnrollmentsEnumerated(mem::take(&mut enumeration.enrollment_ids))
                })
            }
        }
    }
}

impl From<VendorError> for FrameworkError {
    fn from(error: VendorError) -> Self {
        let (error, vendor_code) = match error {
            VendorError::HwUnavailable => (Error::HW_UNAVAILABLE, 0),
            VendorError::UnableToProcess | VendorError::Unknown(_) => (Error::UNABLE_TO_PROCESS, 0),
            VendorError::Timeout => (Error::TIMEOUT, 0),
            VendorError::NoSpace => (Error::NO_SPACE, 0),
            VendorError::Canceled => (Error::CANCELED, 0),
            VendorError::UnableToRemove => (Error::UNABLE_TO_REMOVE, 0),
            VendorError::Lockout(code) | VendorError::Vendor(code) => (Error::VENDOR, code),
        };
        Self { error, vendor_code }
    }
}

impl From<VendorAcquired> for FrameworkAcquired {
    fn from(acquired: VendorAcquired) -> Self {
        let (info, vendor_code) = match acquired {
            VendorAcquired::Good => (AcquiredInfo::GOOD, 0),
            VendorAcquired::Partial => (AcquiredInfo::PARTIAL, 0),
            VendorAcquired::Insufficient | VendorAcquired::Unknown(_) => {
                (AcquiredInfo::INSUFFICIENT, 0)
            }
            VendorAcquired::ImagerDirty => (AcquiredInfo::SENSOR_DIRTY, 0),
            VendorAcquired::TooSlow => (AcquiredInfo::TOO_SLOW, 0),
            VendorAcquired::TooFast => (AcquiredInfo::TOO_FAST, 0),
            VendorAcquired::Vendor(code) => (AcquiredInfo::VENDOR, code),
        };
        Self { info, vendor_code }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{auth_token::LegacyAuthToken, vendor::Finger};

    fn enumerating(id: u32, remaining_templates: u32) -> VendorMessage {
        VendorMessage::Enumerating { finger: Finger { group: 0, id }, remaining_templates }
    }

    #[test]
    fn withholds_vendor_acquired_info() {
        let reaction = VendorMessage::Acquired(VendorAcquired::Vendor(5))
            .reaction(&mut Enumeration::default());
        assert!(matches!(reaction, Some(Reaction::VendorAcquired { vendor_code: 5 })));
    }

    #[test]
    fn reports_the_enumeration_once_every_template_is_reported() {
        let mut enumeration = Enumeration::default();
        assert!(enumerating(3, 2).reaction(&mut enumeration).is_none());
        assert!(enumerating(5, 1).reaction(&mut enumeration).is_none());
        assert!(matches!(
            enumerating(8, 0).reaction(&mut enumeration),
            Some(Reaction::EnrollmentsEnumerated(ids)) if ids == [3, 5, 8]
        ));
        assert!(matches!(
            enumerating(0, 0).reaction(&mut enumeration),
            Some(Reaction::EnrollmentsEnumerated(ids)) if ids == [0]
        ));
    }

    #[test]
    fn reads_finger_zero_as_a_failed_authentication() {
        let token = LegacyAuthToken {
            challenge: 1,
            user_id: 2,
            authenticator_id: 3,
            authenticator_type: 2,
            timestamp_ms: 4,
            hmac: [7; 32],
        };
        let authenticated =
            |id| VendorMessage::Authenticated { finger: Finger { group: 0, id }, token };
        let mut enumeration = Enumeration::default();
        assert!(matches!(
            authenticated(0).reaction(&mut enumeration),
            Some(Reaction::AuthenticationFailed)
        ));
        let Some(Reaction::AuthenticationSucceeded { enrollment_id, token: framework }) =
            authenticated(3).reaction(&mut enumeration)
        else {
            panic!("a match on template 3 succeeds");
        };
        assert_eq!(enrollment_id, 3);
        assert_eq!(LegacyAuthToken::try_from(&framework), Ok(token));
    }
}
