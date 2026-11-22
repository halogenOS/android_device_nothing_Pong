// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The charger of the phone: the wired charging switch of the `qcom-battery` class, the output of
//! the wireless receiver, and the status of the battery, which shows whether the battery charges.

use std::{fs, time::Duration};

use charge_limit_hal::{
    sysfs::{OnlineAttribute, WriteOnlySwitch},
    AppliedMode, ChargeMode, Charger, Error, PowerSupplyUevent, SetReason,
};

use crate::receiver::{RegisterPort, SysfsRegisterPort, WirelessReceiver};

/// The charger of the phone. With the wired switch off, a wired charger powers the phone without
/// charging the battery. With the output of the wireless receiver off, the link to a pad remains,
/// and the phone runs on battery.
///
/// The driver is `drivers/power/supply/qti_battery_charger.c` in the kernel of the phone. Only its
/// entry for a factory test, `is_aging_test`, limits the input of a wired charger, so
/// [`ChargeMode::Hold`] and [`ChargeMode::Drain`] both turn the wired switch and the wireless
/// output off.
pub(crate) struct PongCharger<P = SysfsRegisterPort> {
    wired: ForgettableSwitch,
    wireless: WirelessReceiver<P>,
    battery: BatteryStatus,
    /// Online while a wired charger powers the phone. The switch of the wired charger stops the
    /// charging of the battery, not the input.
    wired_online: OnlineAttribute,
}

impl PongCharger {
    pub(crate) const fn new() -> Self {
        Self {
            wired: ForgettableSwitch::new("/sys/class/qcom-battery/usb_charger_en"),
            wireless: WirelessReceiver::new(SysfsRegisterPort::new(
                "/sys/class/qcom-battery/wls_reg",
                "/sys/class/qcom-battery/wls_data",
            )),
            battery: BatteryStatus("/sys/class/power_supply/battery/status"),
            wired_online: OnlineAttribute::new("/sys/class/power_supply/usb/online"),
        }
    }
}

/// The name of the power supply of the wireless input in the driver.
const WIRELESS_SUPPLY: &str = "wireless";

/// How often the HAL checks that the phone still lies on the pad while the output of the receiver
/// is off. Taking the phone off the pad then sends no uevent and no firmware event. Only a read of
/// the receiver that the firmware refuses shows it. The product choice is that the shield on the
/// battery icon goes away within this time after the phone is lifted.
const ON_PAD_CHECK_INTERVAL: Duration = Duration::from_secs(5);

impl<P: RegisterPort> PongCharger<P> {
    /// Turns the wired switch and the wireless output on.
    fn charge(&mut self) -> Result<AppliedMode, Error> {
        let wired = self.wired.set(true);
        let wireless = self.wireless.switch_output_on();
        wired.and(wireless).map(|()| AppliedMode::Charge)
    }

    /// Turns the wired switch and the wireless output off, and returns what the phone does then.
    ///
    /// A wired charger holds the battery. Otherwise the phone runs on battery, with a charger
    /// present while a pad powers the receiver. A battery that charges shows that one of the inputs
    /// is on, whatever the HAL wrote last. Both inputs are then written again. `stop_charging`
    /// returns an error from reading the status after it has set both inputs.
    fn stop_charging(&mut self) -> Result<AppliedMode, Error> {
        let charging = self.battery.is_charging();
        if let Ok(true) = charging {
            self.wired.forget_written_state();
            self.wireless.forget_state();
        }
        let wired = self.wired.set(false);
        let on_pad = self.wireless.switch_output_off();
        let on_pad = wired.and(on_pad)?;
        charging.map(|_charging| ())?;
        Ok(if self.wired_online.is_online()? {
            AppliedMode::Hold
        } else {
            AppliedMode::Drain { charger_present: on_pad }
        })
    }

    /// Passes what the uevent behind `reason` reports about the wireless supply to the receiver.
    fn take_power_supply_change(&mut self, reason: &SetReason) {
        match reason {
            SetReason::PowerSupply(PowerSupplyUevent { name, online: Some(online) })
                if name == WIRELESS_SUPPLY =>
            {
                self.wireless.take_reported_online(*online);
            }
            // The uevents that the HAL missed or could not name may include one of a pad that
            // started to power the receiver.
            SetReason::UnknownPowerSupply => self.wireless.forget_state(),
            SetReason::PowerSupply(_) | SetReason::Target | SetReason::AskedToSetAgain => {}
        }
    }
}

impl<P: RegisterPort> Charger for PongCharger<P> {
    /// Sets the charger to `mode`. The battery status and the uevents of the wireless supply show
    /// whether the HAL has to write an input again.
    fn set(&mut self, mode: ChargeMode, reason: &SetReason) -> Result<AppliedMode, Error> {
        self.take_power_supply_change(reason);
        match mode {
            ChargeMode::Charge => self.charge(),
            ChargeMode::Hold | ChargeMode::Drain => self.stop_charging(),
        }
    }

    /// While a pad powers the receiver with its output off, asks to be set again, since each set
    /// reads whether the pad still powers the receiver.
    fn interval_to_set_again(&self, applied: AppliedMode) -> Option<Duration> {
        matches!(applied, AppliedMode::Drain { charger_present: true })
            .then_some(ON_PAD_CHECK_INTERVAL)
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
    use std::{env, fs, path::PathBuf, process, rc::Rc};

    use charge_limit_hal::{sysfs::OnlineAttribute, OnlineReport};

    use super::{
        AppliedMode, BatteryStatus, ChargeMode, Charger, Error, ForgettableSwitch, PongCharger,
        PowerSupplyUevent, SetReason, WirelessReceiver, WIRELESS_SUPPLY,
    };
    use crate::receiver::{tests::FakeReceiver, RxCommand};

    /// The charger with the stand-in receiver of [`Nodes`].
    type TestCharger = PongCharger<Rc<FakeReceiver>>;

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

    /// Files in place of the nodes of the charger, in a directory named after the test, and a
    /// wireless receiver on a pad. The directory is removed when the fixture is dropped.
    struct Nodes {
        directory: PathBuf,
        wired: &'static str,
        receiver: Rc<FakeReceiver>,
        battery_status: &'static str,
        wired_online: &'static str,
    }

    impl Nodes {
        /// The nodes of a phone whose battery has the status `status`, on a wired charger and on a
        /// pad, with a wired switch and a wireless output, both not yet written by the charger.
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
                receiver: FakeReceiver::on_pad(),
                battery_status: node("status", status),
                wired_online: node("online", WIRED_ONLINE),
                directory,
            }
        }

        fn charger(&self) -> TestCharger {
            PongCharger {
                wired: ForgettableSwitch::new(self.wired),
                wireless: WirelessReceiver::new(Rc::clone(&self.receiver)),
                battery: BatteryStatus(self.battery_status),
                wired_online: OnlineAttribute::new(self.wired_online),
            }
        }

        /// The state written to the wired switch and to the wireless output since the last call.
        fn take_written(&self) -> [Option<bool>; 2] {
            let text = fs::read_to_string(self.wired).unwrap();
            fs::write(self.wired, UNWRITTEN).unwrap();
            let wired = match text.as_str() {
                UNWRITTEN => None,
                "0" => Some(false),
                "1" => Some(true),
                other => panic!("the charger wrote {other:?} to {}", self.wired),
            };
            let wireless = match self.receiver.take_commands().as_slice() {
                [] => None,
                [RxCommand::OutputOff] => Some(false),
                [RxCommand::OutputOn] => Some(true),
                commands => panic!("the charger sent {commands:?} to the wireless receiver"),
            };
            [wired, wireless]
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

    /// Sets `mode` for a test that checks the writes to the inputs.
    fn set_inputs(charger: &mut TestCharger, mode: ChargeMode, reason: &SetReason) {
        let _checked_by_its_own_test = charger.set(mode, reason).unwrap();
    }

    /// The reason of a call for a uevent of the battery, which has no online property.
    fn battery_changed() -> SetReason {
        SetReason::PowerSupply(PowerSupplyUevent { name: "battery".to_owned(), online: None })
    }

    /// The reason of a call for a uevent of the wireless supply that reports it online.
    fn wireless_online() -> SetReason {
        SetReason::PowerSupply(PowerSupplyUevent {
            name: WIRELESS_SUPPLY.to_owned(),
            online: Some(OnlineReport::Online),
        })
    }

    #[test]
    fn the_first_mode_after_a_start_is_written_to_both_inputs() {
        for (mode, on) in
            [(ChargeMode::Charge, true), (ChargeMode::Hold, false), (ChargeMode::Drain, false)]
        {
            let nodes = Nodes::new(&format!("first-{mode:?}"), CHARGING);
            set_inputs(&mut nodes.charger(), mode, &SetReason::Target);
            assert_eq!(nodes.take_written(), [Some(on), Some(on)], "{mode:?}");
        }
    }

    #[test]
    fn a_state_is_written_once_until_the_other_state_is_set() {
        let nodes = Nodes::new("written-once", DISCHARGING);
        let mut charger = nodes.charger();
        set_inputs(&mut charger, ChargeMode::Hold, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(false), Some(false)]);

        set_inputs(&mut charger, ChargeMode::Hold, &SetReason::Target);
        set_inputs(&mut charger, ChargeMode::Drain, &SetReason::Target);
        assert_eq!(nodes.take_written(), [None, None]);

        set_inputs(&mut charger, ChargeMode::Charge, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(true), Some(true)]);

        set_inputs(&mut charger, ChargeMode::Charge, &SetReason::Target);
        assert_eq!(nodes.take_written(), [None, None]);
    }

    #[test]
    fn both_inputs_are_turned_off_again_while_the_battery_charges() {
        let nodes = Nodes::new("charges-on", DISCHARGING);
        let mut charger = nodes.charger();
        set_inputs(&mut charger, ChargeMode::Hold, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(false), Some(false)]);

        fs::write(nodes.battery_status, CHARGING).unwrap();
        set_inputs(&mut charger, ChargeMode::Hold, &battery_changed());
        assert_eq!(nodes.take_written(), [Some(false), Some(false)]);

        fs::write(nodes.battery_status, DISCHARGING).unwrap();
        set_inputs(&mut charger, ChargeMode::Hold, &battery_changed());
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

        set_inputs(&mut charger, ChargeMode::Hold, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(false), None]);
    }

    #[test]
    fn the_applied_mode_follows_the_input_that_powers_the_phone() {
        let nodes = Nodes::new("applied-mode", DISCHARGING);
        let mut charger = nodes.charger();
        let drain = |on_pad| AppliedMode::Drain { charger_present: on_pad };
        for (online, on_pad, mode, applied) in [
            (WIRED_ONLINE, true, ChargeMode::Charge, AppliedMode::Charge),
            (WIRED_ONLINE, true, ChargeMode::Hold, AppliedMode::Hold),
            (WIRED_ONLINE, false, ChargeMode::Drain, AppliedMode::Hold),
            (WIRED_OFFLINE, true, ChargeMode::Charge, AppliedMode::Charge),
            (WIRED_OFFLINE, true, ChargeMode::Hold, drain(true)),
            (WIRED_OFFLINE, true, ChargeMode::Drain, drain(true)),
            (WIRED_OFFLINE, false, ChargeMode::Hold, drain(false)),
            (WIRED_OFFLINE, false, ChargeMode::Drain, drain(false)),
        ] {
            fs::write(nodes.wired_online, online).unwrap();
            // A phone put on a pad brings a uevent of the wireless supply online.
            let reason = if on_pad && !nodes.receiver.is_powered() {
                wireless_online()
            } else {
                SetReason::Target
            };
            nodes.receiver.set_powered(on_pad);
            assert_eq!(
                charger.set(mode, &reason).unwrap(),
                applied,
                "{mode:?} with usb/online {online:?}, on a pad: {on_pad}"
            );
        }
    }

    #[test]
    fn off_a_pad_the_receiver_is_asked_again_once_the_wireless_supply_is_online() {
        let nodes = Nodes::new("pad-placed", DISCHARGING);
        let mut charger = nodes.charger();
        nodes.receiver.set_powered(false);
        set_inputs(&mut charger, ChargeMode::Hold, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(false), None]);
        assert_eq!(nodes.receiver.take_requests(), 1);

        set_inputs(&mut charger, ChargeMode::Hold, &battery_changed());
        assert_eq!(nodes.receiver.take_requests(), 0);

        nodes.receiver.set_powered(true);
        set_inputs(&mut charger, ChargeMode::Hold, &wireless_online());
        assert_eq!(nodes.take_written(), [None, Some(false)]);
    }

    #[test]
    fn the_wireless_supply_reported_online_again_on_a_pad_gets_no_second_output_off() {
        let nodes = Nodes::new("online-again", DISCHARGING);
        let mut charger = nodes.charger();
        set_inputs(&mut charger, ChargeMode::Hold, &wireless_online());
        set_inputs(&mut charger, ChargeMode::Hold, &wireless_online());
        assert_eq!(nodes.receiver.take_commands(), [RxCommand::OutputOff]);
    }

    #[test]
    fn a_pad_put_back_unseen_by_the_hal_gets_the_output_switched_off_at_its_uevent() {
        let nodes = Nodes::new("pad-put-back", DISCHARGING);
        let mut charger = nodes.charger();
        set_inputs(&mut charger, ChargeMode::Hold, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(false), Some(false)]);

        nodes.receiver.set_powered(false);
        nodes.receiver.set_powered(true);
        set_inputs(&mut charger, ChargeMode::Hold, &battery_changed());
        assert_eq!(nodes.take_written(), [None, None]);

        set_inputs(&mut charger, ChargeMode::Hold, &wireless_online());
        assert_eq!(nodes.take_written(), [None, Some(false)]);
    }

    #[test]
    fn a_phone_taken_off_the_pad_is_seen_at_the_next_set_it_asked_for() {
        let nodes = Nodes::new("pad-lifted", DISCHARGING);
        fs::write(nodes.wired_online, WIRED_OFFLINE).unwrap();
        let mut charger = nodes.charger();
        let on_pad = charger.set(ChargeMode::Drain, &SetReason::Target).unwrap();
        assert_eq!(on_pad, AppliedMode::Drain { charger_present: true });
        assert!(charger.interval_to_set_again(on_pad).is_some());

        nodes.receiver.set_powered(false);
        let lifted = charger.set(ChargeMode::Drain, &SetReason::AskedToSetAgain).unwrap();
        assert_eq!(lifted, AppliedMode::Drain { charger_present: false });
        assert!(charger.interval_to_set_again(lifted).is_none());
    }

    #[test]
    fn one_refused_read_on_a_pad_keeps_the_charger_present() {
        let nodes = Nodes::new("refused-once", DISCHARGING);
        fs::write(nodes.wired_online, WIRED_OFFLINE).unwrap();
        let mut charger = nodes.charger();
        let on_pad = AppliedMode::Drain { charger_present: true };
        assert_eq!(charger.set(ChargeMode::Drain, &SetReason::Target).unwrap(), on_pad);

        nodes.receiver.refuse_next_read();
        assert_eq!(charger.set(ChargeMode::Drain, &SetReason::AskedToSetAgain).unwrap(), on_pad);
        assert_eq!(charger.set(ChargeMode::Drain, &SetReason::AskedToSetAgain).unwrap(), on_pad);
    }

    #[test]
    fn an_unreadable_receiver_fails_drain_off_the_cable() {
        let nodes = Nodes::new("unreadable-receiver", DISCHARGING);
        let mut charger = nodes.charger();
        fs::write(nodes.wired_online, WIRED_OFFLINE).unwrap();
        set_inputs(&mut charger, ChargeMode::Drain, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(false), Some(false)]);

        nodes.receiver.fail_with(Some(libc::EIO));
        let failed = charger.set(ChargeMode::Drain, &SetReason::Target);
        assert!(matches!(failed, Err(Error::ReadAttribute(..))), "{failed:?}");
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

        set_inputs(&mut charger, ChargeMode::Charge, &SetReason::Target);
        assert_eq!(nodes.take_written(), [Some(true), Some(true)]);
    }
}
