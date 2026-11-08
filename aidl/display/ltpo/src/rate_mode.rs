// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The refresh rate mode chosen in the display settings.

use std::str::FromStr;

use log::warn;
use rustutils::android::system_properties;

use crate::{error::Error, refresh_rate::RefreshRate};

const PROPERTY: &str = "persist.sys.sfm.mode";

/// Which rates the panel may run at, from `persist.sys.sfm.mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateMode {
    /// Only the full rate. Init stops the HAL in this mode.
    Off,
    /// Only the idle and the full rate.
    Idle,
    /// Every rate of the panel.
    Vrr,
}

impl RateMode {
    /// The mode set in the property.
    pub fn read() -> Self {
        Self::from_property(system_properties::read(PROPERTY).map_err(Error::ReadRateMode))
    }

    /// The mode of a property value. A value that cannot be read or parsed allows the idle and
    /// the full rate.
    fn from_property(value: Result<Option<String>, Error>) -> Self {
        value
            .and_then(|value| value.ok_or(Error::RateModeUnset))
            .and_then(|text| text.parse())
            .unwrap_or_else(|error| {
                warn!("{}, allowing only the idle and the full rate", error.describe());
                Self::Idle
            })
    }

    /// The rate in Hz allowed in this mode for `target_hz`.
    pub fn allowed_hz(self, target_hz: i32) -> i32 {
        match self {
            Self::Vrr => target_hz,
            Self::Idle if target_hz <= RefreshRate::IDLE.hz() => RefreshRate::IDLE.hz(),
            Self::Idle | Self::Off => RefreshRate::FULL.hz(),
        }
    }
}

impl FromStr for RateMode {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        match text {
            "off" => Ok(Self::Off),
            "idle" => Ok(Self::Idle),
            "vrr" => Ok(Self::Vrr),
            unknown => Err(Error::UnknownRateMode(unknown.to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RateMode;
    use crate::{error::Error, refresh_rate::RefreshRate};

    const IDLE: i32 = RefreshRate::IDLE.hz();
    const FULL: i32 = RefreshRate::FULL.hz();

    #[test]
    fn idle_mode_allows_only_the_idle_and_the_full_rate() {
        let allowed =
            [IDLE - 2, IDLE, IDLE + 1, FULL / 2, FULL].map(|hz| RateMode::Idle.allowed_hz(hz));
        assert_eq!(allowed, [IDLE, IDLE, FULL, FULL, FULL]);
    }

    #[test]
    fn off_mode_allows_only_the_full_rate() {
        assert_eq!([IDLE, FULL / 2, FULL].map(|hz| RateMode::Off.allowed_hz(hz)), [FULL; 3]);
    }

    #[test]
    fn vrr_mode_passes_the_target_through() {
        assert_eq!([IDLE, 24, FULL].map(|hz| RateMode::Vrr.allowed_hz(hz)), [IDLE, 24, FULL]);
    }

    #[test]
    fn property_values_other_than_a_known_mode_mean_idle() {
        let mode = |value| RateMode::from_property(value);
        assert_eq!(mode(Ok(Some("vrr".to_owned()))), RateMode::Vrr);
        assert_eq!(mode(Ok(Some("off".to_owned()))), RateMode::Off);
        assert_eq!(mode(Ok(Some("VRR".to_owned()))), RateMode::Idle);
        assert_eq!(mode(Ok(Some(String::new()))), RateMode::Idle);
        assert_eq!(mode(Ok(None)), RateMode::Idle);
        assert_eq!(mode(Err(Error::RateModeUnset)), RateMode::Idle);
    }
}
