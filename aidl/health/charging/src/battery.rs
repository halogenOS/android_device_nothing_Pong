// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The level of the battery, read from the battery driver.

use std::ops::RangeInclusive;

use crate::{error::Error, sysfs::Attribute};

/// The level shown to the user, read from the battery driver.
const CAPACITY: Attribute = Attribute::decimal("/sys/class/power_supply/battery/capacity");

pub const PERCENT: RangeInclusive<i32> = 0..=100;

/// A battery level in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BatteryLevel(u8);

impl BatteryLevel {
    /// Reads the battery level from the driver.
    pub fn read() -> Result<Self, Error> {
        let value = CAPACITY.read()?;
        Self::within(PERCENT, value)
            .ok_or(Error::UnexpectedValue { attribute: CAPACITY.path(), value })
    }

    /// The level of `percent`, if `levels` contains it.
    pub fn within(levels: RangeInclusive<i32>, percent: i32) -> Option<Self> {
        u8::try_from(percent).ok().filter(|_| levels.contains(&percent)).map(Self)
    }

    pub const fn percent(self) -> u8 {
        self.0
    }

    /// Returns the level `points` percent below this one, or 0.
    pub const fn lowered_by(self, points: u8) -> Self {
        Self(self.0.saturating_sub(points))
    }
}
