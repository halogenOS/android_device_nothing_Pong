// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The charger of the phone: the wired and the wireless charging switch of the `qcom-battery`
//! class.

use log::{error, info};

use crate::{battery::BatteryLevel, error::Error, sysfs::Attribute};

/// Charging stops at the target and starts again once the level falls more than this many
/// percent below it, the margin used by the framework service of the Lineage health HAL.
const RECHARGE_MARGIN: u8 = 4;

/// What the charger does with the power from a plugged-in charger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChargeMode {
    /// The charger charges the battery.
    Charge,
    /// The battery is not charged. A wired charger powers the phone. The wireless charger is
    /// disconnected, so the phone runs on battery.
    Stop,
}

impl ChargeMode {
    /// The mode for a battery at `level` with the given `target`, when the charger is in
    /// `current` mode. Between the target and the recharge margin below it, the mode does not
    /// change. The margin is narrower for a target too low to have the full margin below it, so
    /// the battery never falls below 0 before charging starts.
    pub fn toward(target: BatteryLevel, level: BatteryLevel, current: Self) -> Self {
        let margin = RECHARGE_MARGIN.min(target.percent().saturating_sub(1));
        if level >= target {
            Self::Stop
        } else if level < target.lowered_by(margin) {
            Self::Charge
        } else {
            current
        }
    }

    const fn charging_enabled(self) -> bool {
        matches!(self, Self::Charge)
    }
}

/// The charger. Dropping it restores normal charging.
pub struct Charger {
    wired: Switch,
    wireless: Switch,
}

impl Charger {
    pub const fn new() -> Self {
        Self {
            wired: Switch(Attribute::decimal("/sys/class/qcom-battery/usb_charger_en")),
            wireless: Switch(Attribute::hexadecimal("/sys/class/qcom-battery/wls_en")),
        }
    }

    /// The mode the switches are in: charge only while both are on.
    pub fn mode(&self) -> Result<ChargeMode, Error> {
        let charging = self.wired.read()? && self.wireless.read()?;
        Ok(if charging { ChargeMode::Charge } else { ChargeMode::Stop })
    }

    /// Sets the wired and then the wireless switch, also when the wired switch fails, and
    /// returns the first error.
    pub fn set(&mut self, mode: ChargeMode) -> Result<(), Error> {
        let wired = self.wired.set(mode.charging_enabled());
        let wireless = self.wireless.set(mode.charging_enabled());
        wired.and(wireless)
    }
}

impl Drop for Charger {
    fn drop(&mut self) {
        if let Err(error) = self.set(ChargeMode::Charge) {
            error!("Cannot return to normal charging: {}", error.describe());
        }
    }
}

/// A switch of a charger driver in sysfs. The driver reads any value other than 0 as on, and
/// accepts 0 and 1 as written values.
struct Switch(Attribute);

impl Switch {
    /// Writes `on` when the switch is not in that state, or when its state cannot be read. Writing
    /// 1 to the wireless switch connects the wireless charger again, so a switch already on is not
    /// written.
    fn set(&self, on: bool) -> Result<(), Error> {
        let state = self.read();
        if state.as_ref().is_ok_and(|&state| state == on) {
            return Ok(());
        }
        self.0.write(i32::from(on))?;
        info!("Set {} to {}", self.0.path(), i32::from(on));
        state.map(|_written| ())
    }

    fn read(&self) -> Result<bool, Error> {
        self.0.read().map(|value| value != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::{ChargeMode, Switch, RECHARGE_MARGIN};
    use crate::{
        battery::{BatteryLevel, PERCENT},
        error::Error,
        sysfs::{fixture::AttributeFile, Attribute},
    };

    fn level(percent: i32) -> BatteryLevel {
        BatteryLevel::within(PERCENT, percent).unwrap()
    }

    #[test]
    fn charging_stops_at_the_target_and_starts_below_the_margin() {
        let target = level(80);
        let margin = i32::from(RECHARGE_MARGIN);
        let toward = |percent, current| ChargeMode::toward(target, level(percent), current);
        assert_eq!(toward(80, ChargeMode::Charge), ChargeMode::Stop);
        assert_eq!(toward(95, ChargeMode::Charge), ChargeMode::Stop);
        assert_eq!(toward(80 - margin, ChargeMode::Stop), ChargeMode::Stop);
        assert_eq!(toward(80 - margin - 1, ChargeMode::Stop), ChargeMode::Charge);
    }

    #[test]
    fn inside_the_margin_the_mode_does_not_change() {
        let target = level(80);
        for percent in 80 - i32::from(RECHARGE_MARGIN)..80 {
            for current in [ChargeMode::Charge, ChargeMode::Stop] {
                assert_eq!(ChargeMode::toward(target, level(percent), current), current);
            }
        }
    }

    #[test]
    fn a_target_below_the_full_margin_charges_before_the_battery_is_empty() {
        for target in 1..=i32::from(RECHARGE_MARGIN) {
            let charges_at_0 = ChargeMode::toward(level(target), level(0), ChargeMode::Stop);
            assert_eq!(charges_at_0, ChargeMode::Charge, "target {target}%");
        }
    }

    #[test]
    fn a_switch_writes_only_a_changed_state() {
        let file = AttributeFile::new("switch-change", "0\n");
        let switch = Switch(Attribute::decimal(file.0));
        switch.set(true).unwrap();
        assert_eq!(file.text(), "1");

        let unchanged = AttributeFile::new("switch-unchanged", "0x1\n");
        Switch(Attribute::hexadecimal(unchanged.0)).set(true).unwrap();
        assert_eq!(unchanged.text(), "0x1\n");
    }

    #[test]
    fn a_switch_reads_any_value_other_than_0_as_on() {
        let file = AttributeFile::new("switch-other", "0x2\n");
        assert!(Switch(Attribute::hexadecimal(file.0)).read().unwrap());
    }

    #[test]
    fn a_switch_is_written_also_when_its_state_cannot_be_read() {
        let file = AttributeFile::absent("switch-unreadable");
        let result = Switch(Attribute::decimal(file.0)).set(false);
        assert!(matches!(result, Err(Error::ReadAttribute(..))));
        assert_eq!(file.text(), "0");
    }
}
