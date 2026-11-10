// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The charger of the phone: the wired and the wireless charging switch of the `qcom-battery`
//! class.

use std::{fs, num::ParseIntError};

use charge_limit_hal::{sysfs::Switch, ChargeMode, Charger, Error};

/// The charger of the phone. With both switches off, a wired charger powers the phone without
/// charging the battery. The wireless charger is disconnected, so the phone runs on battery.
///
/// The driver is `drivers/power/supply/qti_battery_charger.c` in the kernel of the phone. It
/// prints `usb_charger_en` as `%d` and `wls_en` as `0x%x`. Only its entry for a factory test,
/// `is_aging_test`, limits the input of a wired charger, so [`ChargeMode::Hold`] and
/// [`ChargeMode::Drain`] both turn the two switches off.
pub(crate) struct PongCharger {
    wired: Switch,
    wireless: WirelessSwitch,
}

impl PongCharger {
    pub(crate) const fn new() -> Self {
        Self {
            wired: Switch::new("/sys/class/qcom-battery/usb_charger_en"),
            wireless: WirelessSwitch("/sys/class/qcom-battery/wls_en"),
        }
    }
}

impl Charger for PongCharger {
    /// Sets the wired and then the wireless switch, also when the wired switch fails, and returns
    /// the first error.
    fn set(&mut self, mode: ChargeMode) -> Result<(), Error> {
        let charge = match mode {
            ChargeMode::Charge => true,
            ChargeMode::Hold | ChargeMode::Drain => false,
        };
        let wired = self.wired.set(charge);
        let wireless = self.wireless.set(charge);
        wired.and(wireless)
    }
}

/// The wireless charging switch at the given path. Its driver prints the state as `0x%x`, which
/// [`Switch`] does not read.
struct WirelessSwitch(&'static str);

impl WirelessSwitch {
    /// Writes `on` only if the switch has the other value.
    fn set(&self, on: bool) -> Result<(), Error> {
        if self.read()? != on {
            Switch::new(self.0).write(on)?;
        }
        Ok(())
    }

    fn read(&self) -> Result<bool, Error> {
        let text =
            fs::read_to_string(self.0).map_err(|error| Error::ReadAttribute(self.0, error))?;
        is_on(&text).map_err(|error| Error::ParseAttribute(self.0, error))
    }
}

/// Whether the wireless charging switch is on in `text`, the number printed by its driver.
/// `charging_en_show` of the driver takes any number other than 0 as on. A number without the
/// `0x` prefix gives the same state: it is 0 in hexadecimal exactly when it is 0 in decimal.
fn is_on(text: &str) -> Result<bool, ParseIntError> {
    let text = text.trim();
    u32::from_str_radix(text.strip_prefix("0x").unwrap_or(text), 16).map(|number| number != 0)
}

#[cfg(test)]
mod tests {
    use super::is_on;

    #[test]
    fn the_switch_is_on_for_any_number_other_than_0() {
        assert_eq!(is_on("0x0\n"), Ok(false));
        assert_eq!(is_on("0x1\n"), Ok(true));
        assert_eq!(is_on("0xa\n"), Ok(true));
    }

    #[test]
    fn text_that_is_not_a_number_is_an_error() {
        for text in ["on\n", "0x\n", "\n"] {
            assert!(is_on(text).is_err(), "{text:?}");
        }
    }
}
