// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The charger of the phone: the wired and the wireless charging switch of the `qcom-battery`
//! class, and the status of the battery, which shows whether the battery charges.

use std::fs;

use charge_limit_hal::{
    sysfs::{Attribute, WriteOnlySwitch},
    AppliedMode, ChargeMode, Charger, Error, SetReason,
};

/// The charger of the phone. With both switches off, a wired charger powers the phone without
/// charging the battery. The wireless charger is disconnected, so the phone runs on battery.
///
/// The driver is `drivers/power/supply/qti_battery_charger.c` in the kernel of the phone. Only its
/// entry for a factory test, `is_aging_test`, limits the input of a wired charger, so
/// [`ChargeMode::Hold`] and [`ChargeMode::Drain`] both turn the two switches off.
pub(crate) struct PongCharger {
    wired: ForgettableSwitch,
    wireless: ForgettableSwitch,
    battery: BatteryStatus,
    /// Not 0 while a wired charger powers the phone. The switch of the wired charger stops the
    /// charging of the battery, not the input.
    wired_online: Attribute,
}

impl PongCharger {
    pub(crate) const fn new() -> Self {
        Self {
            wired: ForgettableSwitch::new("/sys/class/qcom-battery/usb_charger_en"),
            wireless: ForgettableSwitch::new("/sys/class/qcom-battery/wls_en"),
            battery: BatteryStatus("/sys/class/power_supply/battery/status"),
            wired_online: Attribute::new("/sys/class/power_supply/usb/online"),
        }
    }

    /// What the phone does with both switches off: a wired charger holds the battery. Otherwise
    /// the phone runs on battery, and a pad goes undetected once its link is cut.
    fn applied_without_charging(&self) -> Result<AppliedMode, Error> {
        Ok(if self.wired_online.read()? == 0 {
            AppliedMode::Drain { charger_present: false }
        } else {
            AppliedMode::Hold
        })
    }

    /// Turns both switches off. A battery that charges shows that a switch is on, whatever the HAL
    /// wrote last, so both switches are then written again. A status that cannot be read is
    /// returned as the error once the switches are set.
    fn stop_charging(&mut self) -> Result<(), Error> {
        let charging = self.battery.is_charging();
        if let Ok(true) = charging {
            self.wired.forget_written_state();
            self.wireless.forget_written_state();
        }
        self.set_both_switches(false)?;
        charging.map(|_charging| ())
    }

    /// Sets the wired and then the wireless switch, also when the wired switch fails, and returns
    /// the first error.
    fn set_both_switches(&mut self, on: bool) -> Result<(), Error> {
        let wired = self.wired.set(on);
        let wireless = self.wireless.set(on);
        wired.and(wireless)
    }
}

impl Charger for PongCharger {
    /// Sets the charger to `mode` the same way for every reason: the status of the battery shows
    /// whether a switch has to be written again.
    fn set(&mut self, mode: ChargeMode, _reason: &SetReason) -> Result<AppliedMode, Error> {
        match mode {
            ChargeMode::Charge => self.set_both_switches(true).map(|()| AppliedMode::Charge),
            ChargeMode::Hold | ChargeMode::Drain => {
                self.stop_charging()?;
                self.applied_without_charging()
            }
        }
    }
}

/// A charging switch that the HAL never reads back, since after a restart of the phone the driver
/// has reported the wired switch as off while the battery charged. Unlike [`WriteOnlySwitch`], its
/// state written last can be cleared.
struct ForgettableSwitch {
    path: &'static str,
    switch: WriteOnlySwitch,
}

impl ForgettableSwitch {
    const fn new(path: &'static str) -> Self {
        Self { path, switch: WriteOnlySwitch::new(path) }
    }

    fn set(&mut self, on: bool) -> Result<(), Error> {
        self.switch.set(on)
    }

    /// Makes the next [`ForgettableSwitch::set`] write the switch, whatever state was written
    /// last.
    fn forget_written_state(&mut self) {
        self.switch = WriteOnlySwitch::new(self.path);
    }
}

/// The `status` attribute of the battery, at the given path.
struct BatteryStatus(&'static str);

impl BatteryStatus {
    /// The status of a battery that charges, from `Documentation/ABI/testing/sysfs-class-power` in
    /// the kernel.
    const CHARGING: &'static str = "Charging";

    /// Whether the battery charges.
    fn is_charging(&self) -> Result<bool, Error> {
        fs::read_to_string(self.0)
            .map(|status| status.trim_end() == Self::CHARGING)
            .map_err(|error| Error::ReadAttribute(self.0, error))
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::PathBuf, process};

    use charge_limit_hal::sysfs::Attribute;

    use super::{
        AppliedMode, BatteryStatus, ChargeMode, Charger, Error, ForgettableSwitch, PongCharger,
        SetReason,
    };

    /// The text in the file of a switch that the charger has not written.
    const UNWRITTEN: &str = "unwritten";

    /// The text printed by the kernel for a battery that charges.
    const CHARGING: &str = "Charging\n";

    /// The text printed by the kernel for a battery that powers the phone.
    const DISCHARGING: &str = "Discharging\n";

    /// The text printed by the kernel for a wired charger that powers the phone.
    const WIRED_ONLINE: &str = "1\n";

    /// The text printed by the kernel without a wired charger.
    const WIRED_OFFLINE: &str = "0\n";

    /// Files in place of the nodes of the charger, in a directory named after the test. The
    /// directory is removed when the fixture is dropped.
    struct Nodes {
        directory: PathBuf,
        wired: &'static str,
        wireless: &'static str,
        battery_status: &'static str,
        wired_online: &'static str,
    }

    impl Nodes {
        /// The nodes of a phone whose battery has the status `status`, on a wired charger, with
        /// two switches that the charger has not written.
        fn new(test: &str, status: &str) -> Self {
            let directory = env::temp_dir().join(format!("{test}-{}", process::id()));
            fs::create_dir(&directory).unwrap();
            let node = |name: &str, text: &str| {
                let path = directory.join(name);
                fs::write(&path, text).unwrap();
                &*String::leak(path.into_os_string().into_string().unwrap())
            };
            Self {
                wired: node("usb_charger_en", UNWRITTEN),
                wireless: node("wls_en", UNWRITTEN),
                battery_status: node("status", status),
                wired_online: node("online", WIRED_ONLINE),
                directory,
            }
        }

        fn charger(&self) -> PongCharger {
            PongCharger {
                wired: ForgettableSwitch::new(self.wired),
                wireless: ForgettableSwitch::new(self.wireless),
                battery: BatteryStatus(self.battery_status),
                wired_online: Attribute::new(self.wired_online),
            }
        }

        /// The state written to the wired and to the wireless switch since the last call.
        fn take_written(&self) -> [Option<bool>; 2] {
            [self.wired, self.wireless].map(|switch| {
                let text = fs::read_to_string(switch).unwrap();
                fs::write(switch, UNWRITTEN).unwrap();
                match text.as_str() {
                    UNWRITTEN => None,
                    "0" => Some(false),
                    "1" => Some(true),
                    other => panic!("the charger wrote {other:?} to {switch}"),
                }
            })
        }

        /// Puts a directory in place of the wired switch, so a write to the switch fails.
        fn break_wired_switch(&self) {
            fs::remove_file(self.wired).unwrap();
            fs::create_dir(self.wired).unwrap();
        }

        fn repair_wired_switch(&self) {
            fs::remove_dir(self.wired).unwrap();
            fs::write(self.wired, UNWRITTEN).unwrap();
        }
    }

    impl Drop for Nodes {
        fn drop(&mut self) {
            let _left_behind = fs::remove_dir_all(&self.directory);
        }
    }

    /// Sets `mode` for a test that checks the writes to the switches.
    fn set_switches(charger: &mut PongCharger, mode: ChargeMode, reason: &SetReason) {
        let _checked_by_its_own_test = charger.set(mode, reason).unwrap();
    }

    #[test]
    fn the_first_mode_after_a_start_is_written_to_both_switches() {
        for (mode, on) in
            [(ChargeMode::Charge, true), (ChargeMode::Hold, false), (ChargeMode::Drain, false)]
        {
            let nodes = Nodes::new(&format!("first-{mode:?}"), CHARGING);
            set_switches(&mut nodes.charger(), mode, &SetReason::Target);
            assert_eq!(nodes.take_written(), [Some(on), Some(on)], "{mode:?}");
        }
    }

    #[test]
    fn a_state_is_written_once_until_the_other_state_is_set() {
        let nodes = Nodes::new("written-once", DISCHARGING);
        let mut charger = nodes.charger();
        set_switches(&mut charger, ChargeMode::Hold, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(false), Some(false)]);

        set_switches(&mut charger, ChargeMode::Hold, &SetReason::Target);
        set_switches(&mut charger, ChargeMode::Drain, &SetReason::Target);
        assert_eq!(nodes.take_written(), [None, None]);

        set_switches(&mut charger, ChargeMode::Charge, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(true), Some(true)]);

        set_switches(&mut charger, ChargeMode::Charge, &SetReason::Target);
        assert_eq!(nodes.take_written(), [None, None]);
    }

    #[test]
    fn both_switches_are_turned_off_again_while_the_battery_charges() {
        let nodes = Nodes::new("charges-on", DISCHARGING);
        let mut charger = nodes.charger();
        set_switches(&mut charger, ChargeMode::Hold, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(false), Some(false)]);

        let battery_changed = SetReason::PowerSupply("battery".to_owned());
        fs::write(nodes.battery_status, CHARGING).unwrap();
        set_switches(&mut charger, ChargeMode::Hold, &battery_changed);
        assert_eq!(nodes.take_written(), [Some(false), Some(false)]);

        fs::write(nodes.battery_status, DISCHARGING).unwrap();
        set_switches(&mut charger, ChargeMode::Hold, &battery_changed);
        assert_eq!(nodes.take_written(), [None, None]);
    }

    #[test]
    fn a_switch_that_could_not_be_written_is_written_by_the_next_set() {
        let nodes = Nodes::new("unwritable", DISCHARGING);
        let mut charger = nodes.charger();
        nodes.break_wired_switch();
        let failed = charger.set(ChargeMode::Hold, &SetReason::Target);
        assert!(
            matches!(failed, Err(Error::WriteAttribute(path, _)) if path == nodes.wired),
            "{failed:?}"
        );

        nodes.repair_wired_switch();
        assert_eq!(nodes.take_written(), [None, Some(false)]);

        set_switches(&mut charger, ChargeMode::Hold, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(false), None]);
    }

    #[test]
    fn the_applied_mode_follows_the_input_that_powers_the_phone() {
        let nodes = Nodes::new("applied-mode", DISCHARGING);
        let mut charger = nodes.charger();
        for (online, mode, applied) in [
            (WIRED_ONLINE, ChargeMode::Charge, AppliedMode::Charge),
            (WIRED_ONLINE, ChargeMode::Hold, AppliedMode::Hold),
            (WIRED_ONLINE, ChargeMode::Drain, AppliedMode::Hold),
            (WIRED_OFFLINE, ChargeMode::Charge, AppliedMode::Charge),
            (WIRED_OFFLINE, ChargeMode::Hold, AppliedMode::Drain { charger_present: false }),
            (WIRED_OFFLINE, ChargeMode::Drain, AppliedMode::Drain { charger_present: false }),
        ] {
            fs::write(nodes.wired_online, online).unwrap();
            assert_eq!(
                charger.set(mode, &SetReason::Target).unwrap(),
                applied,
                "{mode:?} with usb/online {online:?}"
            );
        }
    }

    #[test]
    fn an_unreadable_wired_input_fails_only_the_modes_that_stop_charging() {
        let nodes = Nodes::new("unreadable-online", DISCHARGING);
        let mut charger = nodes.charger();
        fs::remove_file(nodes.wired_online).unwrap();
        let failed = charger.set(ChargeMode::Hold, &SetReason::Target);
        assert!(
            matches!(failed, Err(Error::ReadAttribute(path, _)) if path == nodes.wired_online),
            "{failed:?}"
        );
        assert_eq!(nodes.take_written(), [Some(false), Some(false)]);

        assert_eq!(
            charger.set(ChargeMode::Charge, &SetReason::Target).unwrap(),
            AppliedMode::Charge
        );
    }

    #[test]
    fn a_battery_status_that_cannot_be_read_fails_only_the_modes_that_stop_charging() {
        let nodes = Nodes::new("unreadable-status", DISCHARGING);
        let mut charger = nodes.charger();
        fs::remove_file(nodes.battery_status).unwrap();
        let failed = charger.set(ChargeMode::Hold, &SetReason::Target);
        assert!(
            matches!(failed, Err(Error::ReadAttribute(path, _)) if path == nodes.battery_status),
            "{failed:?}"
        );
        assert_eq!(nodes.take_written(), [Some(false), Some(false)]);

        set_switches(&mut charger, ChargeMode::Charge, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(true), Some(true)]);
    }
}
