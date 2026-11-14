// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The wireless receiver of the phone, an ST STWLC38. The charger firmware reads and writes its
//! registers for Linux, through the `wls_reg` and `wls_data` attributes of the `qcom-battery`
//! class.
//!
//! The pad powers the receiver. The driver returns `ENODATA` for every request that the firmware
//! refuses, from `bcdev->error_prop` in `drivers/power/supply/qti_battery_charger.c` of the kernel
//! of the phone. Off a pad the firmware refuses every request. On a pad a refused request is an
//! error.

use std::{fs, io};

use charge_limit_hal::Error;
use log::info;

/// A register of the receiver, by its address. The register map of the STWLC38 is not published;
/// the addresses come from `core/embed/io/power_manager/wireless/stwlc38/stwlc38_defs.h` and
/// `stwlc38.c` of <https://github.com/trezor/trezor-firmware>, checked on 2026-11-14.
#[derive(Clone, Copy)]
#[repr(u16)]
enum Register {
    /// The id of the chip.
    ChipId = 0x0000,
    /// The register for an [`RxCommand`].
    RxCommand = 0x0090,
}

/// A command written to the receiver. Neither ends the power transfer from the pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum RxCommand {
    /// Switches on the output that powers the charger of the phone. A receiver put on a pad
    /// starts with its output on.
    OutputOn = 0x01,
    /// Switches the output off. The charger then does not receive wireless input.
    OutputOff = 0x02,
}

/// What the firmware did with a request to the receiver.
#[derive(Debug)]
pub(crate) enum FirmwareReply {
    /// The firmware passed the request to the receiver.
    Done,
    /// The firmware refused the request, with the error returned by the driver.
    Refused(Error),
}

/// The requests sent by the HAL to the receiver.
pub(crate) trait RegisterPort {
    /// Reads the id of the chip. The firmware passes the request while a pad powers the receiver.
    ///
    /// # Errors
    ///
    /// The error of an attribute that could not be read or written, unless the firmware refused
    /// the request.
    fn read_chip_id(&mut self) -> Result<FirmwareReply, Error>;

    /// Writes `command` to the receiver.
    ///
    /// # Errors
    ///
    /// The error of an attribute that could not be written, unless the firmware refused the
    /// request.
    fn send_command(&mut self, command: RxCommand) -> Result<FirmwareReply, Error>;
}

/// The registers of the receiver in sysfs: the address goes to one attribute, the value is then
/// read from or written to the other.
pub(crate) struct SysfsRegisterPort {
    address: &'static str,
    value: &'static str,
}

impl SysfsRegisterPort {
    pub(crate) const fn new(address: &'static str, value: &'static str) -> Self {
        Self { address, value }
    }

    /// Selects `register` for the next request. The driver reads the address as hexadecimal.
    fn select(&mut self, register: Register) -> Result<FirmwareReply, Error> {
        let path = self.address;
        firmware_reply(fs::write(path, format!("{:04x}", register as u16)), |error| {
            Error::WriteAttribute(path, error)
        })
    }

    /// Selects `register`, then runs `request` unless the firmware refused the selection.
    fn request(
        &mut self,
        register: Register,
        request: impl FnOnce(&'static str) -> Result<FirmwareReply, Error>,
    ) -> Result<FirmwareReply, Error> {
        match self.select(register)? {
            FirmwareReply::Done => request(self.value),
            refused @ FirmwareReply::Refused(_) => Ok(refused),
        }
    }
}

impl RegisterPort for SysfsRegisterPort {
    fn read_chip_id(&mut self) -> Result<FirmwareReply, Error> {
        self.request(Register::ChipId, |path| {
            let read = fs::read_to_string(path).map(|_chip_id_matters_only_as_an_answer| ());
            firmware_reply(read, |error| Error::ReadAttribute(path, error))
        })
    }

    fn send_command(&mut self, command: RxCommand) -> Result<FirmwareReply, Error> {
        self.request(Register::RxCommand, |path| {
            let write = fs::write(path, format!("{:#04x}", command as u8));
            firmware_reply(write, |error| Error::WriteAttribute(path, error))
        })
    }
}

/// The reply of the firmware to a sysfs request that ended with `result`. `describe` turns the
/// error of the driver into the error of the attribute.
fn firmware_reply(
    result: io::Result<()>,
    describe: impl FnOnce(io::Error) -> Error,
) -> Result<FirmwareReply, Error> {
    match result {
        Ok(()) => Ok(FirmwareReply::Done),
        Err(error) if error.raw_os_error() == Some(libc::ENODATA) => {
            Ok(FirmwareReply::Refused(describe(error)))
        }
        Err(error) => Err(describe(error)),
    }
}

/// The receiver, with the command sent to it last.
pub(crate) struct WirelessReceiver<P> {
    port: P,
    /// The command whose effect the output shows, or `None` while that is unknown. Off a pad it is
    /// [`RxCommand::OutputOn`], since a receiver put on a pad starts with its output on.
    output: Option<RxCommand>,
}

impl<P: RegisterPort> WirelessReceiver<P> {
    pub(crate) const fn new(port: P) -> Self {
        Self { port, output: None }
    }

    /// Switches the output on, unless it already is or will be once the phone lies on a pad.
    ///
    /// # Errors
    ///
    /// The error of a request that failed, also of a command refused while a pad powers the
    /// receiver. The next call sends the command again.
    pub(crate) fn switch_output_on(&mut self) -> Result<(), Error> {
        if self.output == Some(RxCommand::OutputOn) {
            return Ok(());
        }
        self.send(RxCommand::OutputOn)
    }

    /// Switches the output off while a pad powers the receiver, and returns whether one does.
    ///
    /// # Errors
    ///
    /// The error of a request that failed, also of a command refused while a pad powers the
    /// receiver. The next call sends the command again.
    pub(crate) fn switch_output_off(&mut self) -> Result<bool, Error> {
        if !self.is_powered()? {
            return Ok(false);
        }
        if self.output != Some(RxCommand::OutputOff) {
            self.send(RxCommand::OutputOff)?;
        }
        Ok(true)
    }

    /// Makes the next switch send its command, whatever command was sent last.
    pub(crate) fn forget_output(&mut self) {
        self.output = None;
    }

    /// Sends `command`. Off a pad there is no output to switch, so a refused command then
    /// succeeds.
    fn send(&mut self, command: RxCommand) -> Result<(), Error> {
        self.output = None;
        match self.port.send_command(command)? {
            FirmwareReply::Done => {
                info!("Sent {command:?} to the wireless receiver");
                self.output = Some(command);
                Ok(())
            }
            FirmwareReply::Refused(error) if self.is_powered()? => Err(error),
            FirmwareReply::Refused(_off_a_pad) => Ok(()),
        }
    }

    /// Whether a pad powers the receiver. Off a pad, the output counts as on.
    fn is_powered(&mut self) -> Result<bool, Error> {
        match self.port.read_chip_id()? {
            FirmwareReply::Done => Ok(true),
            FirmwareReply::Refused(_off_a_pad) => {
                self.output = Some(RxCommand::OutputOn);
                Ok(false)
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        cell::{Cell, RefCell},
        env, fs, io, mem,
        path::PathBuf,
        process,
        rc::Rc,
    };

    use super::{
        Error, FirmwareReply, Register, RegisterPort, RxCommand, SysfsRegisterPort,
        WirelessReceiver,
    };

    /// The path in the errors returned by [`FakeReceiver`].
    const FAKE_VALUE: &str = "wls_data";

    /// A receiver behind the firmware. The firmware refuses every request while no pad powers the
    /// receiver, and the commands sent to it while `refuses_commands` is set.
    #[derive(Default)]
    pub(crate) struct FakeReceiver {
        powered: Cell<bool>,
        refuses_commands: Cell<bool>,
        /// An error number returned for every request in place of a reply of the firmware.
        failure: Cell<Option<i32>>,
        /// The commands written to the receiver since the last [`FakeReceiver::take_commands`].
        commands: RefCell<Vec<RxCommand>>,
    }

    impl FakeReceiver {
        pub(crate) fn on_pad() -> Rc<Self> {
            let receiver = Rc::new(Self::default());
            receiver.set_powered(true);
            receiver
        }

        pub(crate) fn set_powered(&self, powered: bool) {
            self.powered.set(powered);
        }

        pub(crate) fn fail_with(&self, failure: Option<i32>) {
            self.failure.set(failure);
        }

        pub(crate) fn take_commands(&self) -> Vec<RxCommand> {
            mem::take(&mut self.commands.borrow_mut())
        }

        /// The reply to a request, or the error of a request that failed.
        fn reply(
            &self,
            refused: bool,
            describe: fn(io::Error) -> Error,
        ) -> Result<FirmwareReply, Error> {
            if let Some(failure) = self.failure.get() {
                return Err(describe(io::Error::from_raw_os_error(failure)));
            }
            Ok(if refused || !self.powered.get() {
                FirmwareReply::Refused(describe(io::Error::from_raw_os_error(libc::ENODATA)))
            } else {
                FirmwareReply::Done
            })
        }
    }

    impl RegisterPort for Rc<FakeReceiver> {
        fn read_chip_id(&mut self) -> Result<FirmwareReply, Error> {
            self.reply(false, |error| Error::ReadAttribute(FAKE_VALUE, error))
        }

        fn send_command(&mut self, command: RxCommand) -> Result<FirmwareReply, Error> {
            let reply = self.reply(self.refuses_commands.get(), |error| {
                Error::WriteAttribute(FAKE_VALUE, error)
            })?;
            if let FirmwareReply::Done = reply {
                self.commands.borrow_mut().push(command);
            }
            Ok(reply)
        }
    }

    #[test]
    fn off_a_pad_the_output_counts_as_on_and_no_command_is_sent() {
        let fake = Rc::new(FakeReceiver::default());
        let mut receiver = WirelessReceiver::new(Rc::clone(&fake));
        assert!(!receiver.switch_output_off().unwrap());
        receiver.switch_output_on().unwrap();
        assert!(!receiver.switch_output_off().unwrap());
        assert_eq!(fake.take_commands(), []);
    }

    #[test]
    fn a_command_refused_off_a_pad_succeeds_and_is_not_sent_again() {
        let fake = Rc::new(FakeReceiver::default());
        let mut receiver = WirelessReceiver::new(Rc::clone(&fake));
        receiver.switch_output_on().unwrap();

        fake.set_powered(true);
        receiver.switch_output_on().unwrap();
        assert_eq!(fake.take_commands(), []);
    }

    #[test]
    fn the_output_is_switched_off_once_while_a_pad_powers_the_receiver() {
        let fake = FakeReceiver::on_pad();
        let mut receiver = WirelessReceiver::new(Rc::clone(&fake));
        assert!(receiver.switch_output_off().unwrap());
        assert!(receiver.switch_output_off().unwrap());
        assert_eq!(fake.take_commands(), [RxCommand::OutputOff]);
    }

    #[test]
    fn a_pad_that_returns_gets_the_output_switched_off_again() {
        let fake = FakeReceiver::on_pad();
        let mut receiver = WirelessReceiver::new(Rc::clone(&fake));
        assert!(receiver.switch_output_off().unwrap());

        fake.set_powered(false);
        assert!(!receiver.switch_output_off().unwrap());

        fake.set_powered(true);
        assert!(receiver.switch_output_off().unwrap());
        assert_eq!(fake.take_commands(), [RxCommand::OutputOff, RxCommand::OutputOff]);
    }

    #[test]
    fn a_command_refused_on_a_pad_is_an_error_and_is_sent_again() {
        let fake = FakeReceiver::on_pad();
        let mut receiver = WirelessReceiver::new(Rc::clone(&fake));
        fake.refuses_commands.set(true);
        let failed = receiver.switch_output_on();
        assert!(matches!(failed, Err(Error::WriteAttribute(FAKE_VALUE, _))), "{failed:?}");

        fake.refuses_commands.set(false);
        receiver.switch_output_on().unwrap();
        assert_eq!(fake.take_commands(), [RxCommand::OutputOn]);
    }

    #[test]
    fn a_request_that_fails_for_another_reason_is_an_error() {
        let fake = FakeReceiver::on_pad();
        let mut receiver = WirelessReceiver::new(Rc::clone(&fake));
        fake.fail_with(Some(libc::EIO));
        let failed = receiver.switch_output_off();
        assert!(matches!(failed, Err(Error::ReadAttribute(FAKE_VALUE, _))), "{failed:?}");
        let failed = receiver.switch_output_on();
        assert!(matches!(failed, Err(Error::WriteAttribute(FAKE_VALUE, _))), "{failed:?}");
    }

    #[test]
    fn a_forgotten_output_is_switched_again() {
        let fake = FakeReceiver::on_pad();
        let mut receiver = WirelessReceiver::new(Rc::clone(&fake));
        receiver.switch_output_on().unwrap();
        receiver.forget_output();
        receiver.switch_output_on().unwrap();
        assert_eq!(fake.take_commands(), [RxCommand::OutputOn, RxCommand::OutputOn]);
    }

    /// Files in place of the attributes of the receiver, in a directory removed on drop.
    struct PortFiles {
        directory: PathBuf,
        address: &'static str,
        value: &'static str,
    }

    impl PortFiles {
        fn new(test: &str) -> Self {
            let directory = env::temp_dir().join(format!("{test}-{}", process::id()));
            fs::create_dir(&directory).unwrap();
            let path =
                |name: &str| &*String::leak(directory.join(name).to_str().unwrap().to_owned());
            Self { address: path("wls_reg"), value: path("wls_data"), directory }
        }

        /// The address in the address attribute, read as hexadecimal like the driver does.
        fn selected(&self) -> u16 {
            u16::from_str_radix(&fs::read_to_string(self.address).unwrap(), 16).unwrap()
        }
    }

    impl Drop for PortFiles {
        fn drop(&mut self) {
            let _left_behind = fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn the_sysfs_port_writes_the_address_and_the_command_in_the_forms_parsed_by_the_driver() {
        let files = PortFiles::new("receiver-port");
        let mut port = SysfsRegisterPort::new(files.address, files.value);

        assert!(matches!(port.send_command(RxCommand::OutputOff).unwrap(), FirmwareReply::Done));
        assert_eq!(files.selected(), Register::RxCommand as u16);
        let value = fs::read_to_string(files.value).unwrap();
        let command = value.strip_prefix("0x").map(|digits| u8::from_str_radix(digits, 16));
        assert_eq!(command, Some(Ok(RxCommand::OutputOff as u8)), "{value:?}");

        assert!(matches!(port.read_chip_id().unwrap(), FirmwareReply::Done));
        assert_eq!(files.selected(), Register::ChipId as u16);
    }
}
