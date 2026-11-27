// SPDX-FileCopyrightText: 2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The authentication token of the Goodix module, and the translation between that token and the
//! `HardwareAuthToken` of the framework.

use std::fmt;

use android_hardware_keymaster::aidl::android::hardware::keymaster::{
    HardwareAuthToken::HardwareAuthToken, HardwareAuthenticatorType::HardwareAuthenticatorType,
    Timestamp::Timestamp,
};

/// The length of the HMAC in an authentication token.
pub const HMAC_LEN: usize = 32;

/// The fields of the `hw_auth_token_t` of `hardware/hw_auth_token.h`, with every number in host
/// order. The Goodix adapter writes and reads the network order of the module.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct LegacyAuthToken {
    /// The challenge or operation id that the token is for.
    pub challenge: u64,
    /// The secure user id.
    pub user_id: u64,
    /// The secure authenticator id.
    pub authenticator_id: u64,
    /// The `hw_authenticator_type_t`.
    pub authenticator_type: u32,
    /// The time of the authentication in milliseconds.
    pub timestamp_ms: u64,
    /// The HMAC over the other fields.
    pub hmac: [u8; HMAC_LEN],
}

/// A `HardwareAuthToken` whose MAC does not fit the HMAC of the Goodix module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the MAC of the auth token has {len} bytes instead of {HMAC_LEN}")]
pub struct MacLengthError {
    /// The length of the MAC.
    pub len: usize,
}

/// Shows the kind and time of the authentication, and leaves out the ids and the HMAC, which
/// prove it.
impl fmt::Debug for LegacyAuthToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LegacyAuthToken")
            .field("authenticator_type", &self.authenticator_type)
            .field("timestamp_ms", &self.timestamp_ms)
            .finish_non_exhaustive()
    }
}

impl TryFrom<&HardwareAuthToken> for LegacyAuthToken {
    type Error = MacLengthError;

    fn try_from(token: &HardwareAuthToken) -> Result<Self, Self::Error> {
        let hmac = <[u8; HMAC_LEN]>::try_from(token.mac.as_slice())
            .map_err(|_wrong_length| MacLengthError { len: token.mac.len() })?;
        Ok(Self {
            challenge: token.challenge.cast_unsigned(),
            user_id: token.userId.cast_unsigned(),
            authenticator_id: token.authenticatorId.cast_unsigned(),
            authenticator_type: token.authenticatorType.0.cast_unsigned(),
            timestamp_ms: token.timestamp.milliSeconds.cast_unsigned(),
            hmac,
        })
    }
}

impl From<&LegacyAuthToken> for HardwareAuthToken {
    fn from(token: &LegacyAuthToken) -> Self {
        Self {
            challenge: token.challenge.cast_signed(),
            userId: token.user_id.cast_signed(),
            authenticatorId: token.authenticator_id.cast_signed(),
            authenticatorType: HardwareAuthenticatorType(token.authenticator_type.cast_signed()),
            timestamp: Timestamp { milliSeconds: token.timestamp_ms.cast_signed() },
            mac: token.hmac.to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn framework_token(mac_len: u8) -> HardwareAuthToken {
        HardwareAuthToken {
            challenge: -2,
            userId: 0x0102_0304_0506_0708,
            authenticatorId: 42,
            authenticatorType: HardwareAuthenticatorType::FINGERPRINT,
            timestamp: Timestamp { milliSeconds: 0x1122_3344_5566 },
            mac: (1..=mac_len).collect(),
        }
    }

    #[test]
    fn keeps_the_bits_of_every_field() {
        let legacy = LegacyAuthToken::try_from(&framework_token(32)).expect("the MAC fits");
        assert_eq!(legacy.challenge, u64::MAX - 1);
        assert_eq!(legacy.user_id, 0x0102_0304_0506_0708);
        assert_eq!(legacy.authenticator_type, 2);
        assert_eq!(legacy.timestamp_ms, 0x1122_3344_5566);
    }

    #[test]
    fn translates_back_to_the_same_framework_token() {
        let legacy = LegacyAuthToken::try_from(&framework_token(32)).expect("the MAC fits");
        let framework = HardwareAuthToken::from(&legacy);
        assert_eq!(framework.mac, framework_token(32).mac);
        assert_eq!(LegacyAuthToken::try_from(&framework), Ok(legacy));
    }

    #[test]
    fn leaves_the_ids_and_the_hmac_out_of_the_debug_output() {
        let legacy = LegacyAuthToken {
            challenge: 111_111,
            user_id: 222_222,
            authenticator_id: 333_333,
            authenticator_type: 2,
            timestamp_ms: 4,
            hmac: [0xAB; HMAC_LEN],
        };
        let shown = format!("{legacy:?}");
        assert_eq!(shown, "LegacyAuthToken { authenticator_type: 2, timestamp_ms: 4, .. }");
    }

    #[test]
    fn rejects_a_mac_of_another_length() {
        assert_eq!(
            LegacyAuthToken::try_from(&framework_token(31)),
            Err(MacLengthError { len: 31 })
        );
        assert_eq!(
            LegacyAuthToken::try_from(&framework_token(33)),
            Err(MacLengthError { len: 33 })
        );
    }
}
