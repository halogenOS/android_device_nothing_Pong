// SPDX-FileCopyrightText: 2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The legacy fingerprint module from the vendor, a `Goodix` module loaded through libhardware.
//!
//! The module is closed and reachable only through the C structures of `fingerprint.h`, so every
//! call to it is unsafe. libhardware loads it once per process and never unloads it, and the
//! module returns one `fingerprint_device_t`, whose function pointers are valid until it is
//! closed. The device is not tied to a thread, and the session loop calls it from one thread at a
//! time.

use std::{
    ffi::{c_char, c_int, CStr},
    ptr::{self, NonNull},
    sync::OnceLock,
};

use fingerprint_nothing::{
    DeviceOperation, DeviceResult, ExtCommand, Finger, FingerprintDevice, LegacyAuthToken,
    VendorAcquired, VendorError, VendorMessage, VendorMessageSender,
};
use legacy_fingerprint::{
    fingerprint_acquired_info_FINGERPRINT_ACQUIRED_GOOD as ACQUIRED_GOOD,
    fingerprint_acquired_info_FINGERPRINT_ACQUIRED_IMAGER_DIRTY as ACQUIRED_IMAGER_DIRTY,
    fingerprint_acquired_info_FINGERPRINT_ACQUIRED_INSUFFICIENT as ACQUIRED_INSUFFICIENT,
    fingerprint_acquired_info_FINGERPRINT_ACQUIRED_PARTIAL as ACQUIRED_PARTIAL,
    fingerprint_acquired_info_FINGERPRINT_ACQUIRED_TOO_FAST as ACQUIRED_TOO_FAST,
    fingerprint_acquired_info_FINGERPRINT_ACQUIRED_TOO_SLOW as ACQUIRED_TOO_SLOW,
    fingerprint_acquired_info_FINGERPRINT_ACQUIRED_VENDOR_BASE as ACQUIRED_VENDOR_BASE,
    fingerprint_device, fingerprint_error_FINGERPRINT_ERROR_CANCELED as ERROR_CANCELED,
    fingerprint_error_FINGERPRINT_ERROR_HW_UNAVAILABLE as ERROR_HW_UNAVAILABLE,
    fingerprint_error_FINGERPRINT_ERROR_LOCKOUT as ERROR_LOCKOUT,
    fingerprint_error_FINGERPRINT_ERROR_NO_SPACE as ERROR_NO_SPACE,
    fingerprint_error_FINGERPRINT_ERROR_TIMEOUT as ERROR_TIMEOUT,
    fingerprint_error_FINGERPRINT_ERROR_UNABLE_TO_PROCESS as ERROR_UNABLE_TO_PROCESS,
    fingerprint_error_FINGERPRINT_ERROR_UNABLE_TO_REMOVE as ERROR_UNABLE_TO_REMOVE,
    fingerprint_error_FINGERPRINT_ERROR_VENDOR_BASE as ERROR_VENDOR_BASE, fingerprint_finger_id_t,
    fingerprint_msg_t, fingerprint_msg_type_FINGERPRINT_ACQUIRED as ACQUIRED,
    fingerprint_msg_type_FINGERPRINT_AUTHENTICATED as AUTHENTICATED,
    fingerprint_msg_type_FINGERPRINT_ERROR as ERROR,
    fingerprint_msg_type_FINGERPRINT_TEMPLATE_ENROLLING as TEMPLATE_ENROLLING,
    fingerprint_msg_type_FINGERPRINT_TEMPLATE_ENUMERATING as TEMPLATE_ENUMERATING,
    fingerprint_msg_type_FINGERPRINT_TEMPLATE_REMOVED as TEMPLATE_REMOVED, fingerprint_notify_t,
    hw_auth_token_t, hw_device_t, hw_get_module_by_class, hw_module_t,
    FINGERPRINT_HARDWARE_MODULE_ID, HW_AUTH_TOKEN_VERSION,
};
use log::{error, info};

/// The version of the tokens the service hands to the module.
const TOKEN_VERSION: u8 = {
    let [version, 0, 0, 0] = HW_AUTH_TOKEN_VERSION.to_le_bytes() else {
        panic!("HW_AUTH_TOKEN_VERSION fits the version byte of hw_auth_token_t");
    };
    version
};

/// The channel to the session loop, set once by [`GoodixDevice::open`]. The module calls the
/// notify callback without a context, so this channel is the only way from the callback to the
/// service.
static VENDOR_MESSAGES: OnceLock<VendorMessageSender> = OnceLock::new();

/// The opened device of the module. [`GoodixDevice::open`] returns it once per process, so the
/// calls through `&mut self` run one at a time.
pub struct GoodixDevice {
    device: NonNull<fingerprint_device>,
    methods: Methods,
}

/// The function pointers of the device, checked once when it opens.
struct Methods {
    close: unsafe extern "C" fn(*mut hw_device_t) -> c_int,
    set_notify: unsafe extern "C" fn(*mut fingerprint_device, fingerprint_notify_t) -> c_int,
    pre_enroll: unsafe extern "C" fn(*mut fingerprint_device) -> u64,
    enroll:
        unsafe extern "C" fn(*mut fingerprint_device, *const hw_auth_token_t, u32, u32) -> c_int,
    post_enroll: unsafe extern "C" fn(*mut fingerprint_device) -> c_int,
    get_authenticator_id: unsafe extern "C" fn(*mut fingerprint_device) -> u64,
    cancel: unsafe extern "C" fn(*mut fingerprint_device) -> c_int,
    enumerate: unsafe extern "C" fn(*mut fingerprint_device) -> c_int,
    remove: unsafe extern "C" fn(*mut fingerprint_device, u32, u32) -> c_int,
    set_active_group: unsafe extern "C" fn(*mut fingerprint_device, u32, *const c_char) -> c_int,
    authenticate: unsafe extern "C" fn(*mut fingerprint_device, u64, u32) -> c_int,
    goodix_ext_cmd: unsafe extern "C" fn(*mut fingerprint_device, i32, i32) -> c_int,
}

/// A step of opening the module that failed.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    /// The process opened the module before.
    #[error("the fingerprint module is already open in this process")]
    AlreadyOpen,
    /// libhardware cannot load the module.
    #[error("can't open fingerprint HW Module, error {0}")]
    GetModule(i32),
    /// libhardware reported success without a module.
    #[error("No valid fingerprint module")]
    NoModule,
    /// The module does not define an open method.
    #[error("No valid open method")]
    NoOpenMethod,
    /// The open method of the module failed.
    #[error("can't open fingerprint methods, error {0}")]
    Open(i32),
    /// The open method reported success without a device.
    #[error("the fingerprint module did not open a device")]
    NoDevice,
    /// The device does not define one of its methods.
    #[error("the fingerprint device does not define the {0} method")]
    MissingMethod(&'static str),
    /// The device refused the notify callback.
    #[error("can't register fingerprint module callback, error {0}")]
    SetNotify(i32),
}

/// A message type that `fingerprint.h` does not define.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the fingerprint module sent a message of unknown type {0}")]
pub struct UnknownMessageType(i32);

impl GoodixDevice {
    /// Opens the device of the module and registers its notify callback, which sends every
    /// message to `messages`.
    ///
    /// # Errors
    ///
    /// The step that failed, or [`OpenError::AlreadyOpen`] if the process opened the module
    /// before.
    pub fn open(messages: VendorMessageSender) -> Result<Self, OpenError> {
        VENDOR_MESSAGES.set(messages).map_err(|_unused_sender| OpenError::AlreadyOpen)?;
        info!("Opening fingerprint hal library...");
        let mut module: *const hw_module_t = ptr::null();
        // SAFETY: The id is a NUL-terminated string, a null instance selects the default module,
        // and `module` is a live pointer that libhardware writes the loaded module to.
        let status = unsafe {
            hw_get_module_by_class(
                FINGERPRINT_HARDWARE_MODULE_ID.as_ptr().cast(),
                ptr::null(),
                &raw mut module,
            )
        };
        if status != 0 {
            return Err(OpenError::GetModule(status));
        }
        let module = NonNull::new(module.cast_mut()).ok_or(OpenError::NoModule)?;
        // SAFETY: libhardware loaded `module` for the life of the process, and its `methods` is
        // null or points to the methods of the module.
        let methods = unsafe { module.as_ref().methods.as_ref() };
        let open = methods.and_then(|methods| methods.open).ok_or(OpenError::NoOpenMethod)?;
        let mut device: *mut hw_device_t = ptr::null_mut();
        // SAFETY: `open` belongs to `module`, a null id selects the default device, and `device`
        // is a live pointer that the module writes the opened device to.
        let status = unsafe { open(module.as_ptr(), ptr::null(), &raw mut device) };
        if status != 0 {
            return Err(OpenError::Open(status));
        }
        let device =
            NonNull::new(device.cast::<fingerprint_device>()).ok_or(OpenError::NoDevice)?;
        // SAFETY: The module opened `device` as a `fingerprint_device_t`, whose first member is
        // the `hw_device_t` it returned, and frees it only when it is closed.
        let methods = Methods::read(unsafe { device.as_ref() })?;
        let goodix = Self { device, methods };
        // SAFETY: `set_notify` belongs to the open device, and `notify` is valid until the
        // process exits.
        let status = unsafe { (goodix.methods.set_notify)(goodix.device.as_ptr(), Some(notify)) };
        if status != 0 {
            return Err(OpenError::SetNotify(status));
        }
        Ok(goodix)
    }

    fn device(&self) -> *mut fingerprint_device {
        self.device.as_ptr()
    }
}

impl Methods {
    fn read(device: &fingerprint_device) -> Result<Self, OpenError> {
        let missing = OpenError::MissingMethod;
        Ok(Self {
            close: device.common.close.ok_or(missing("close"))?,
            set_notify: device.set_notify.ok_or(missing("set_notify"))?,
            pre_enroll: device.pre_enroll.ok_or(missing("pre_enroll"))?,
            enroll: device.enroll.ok_or(missing("enroll"))?,
            post_enroll: device.post_enroll.ok_or(missing("post_enroll"))?,
            get_authenticator_id: device
                .get_authenticator_id
                .ok_or(missing("get_authenticator_id"))?,
            cancel: device.cancel.ok_or(missing("cancel"))?,
            enumerate: device.enumerate.ok_or(missing("enumerate"))?,
            remove: device.remove.ok_or(missing("remove"))?,
            set_active_group: device.set_active_group.ok_or(missing("set_active_group"))?,
            authenticate: device.authenticate.ok_or(missing("authenticate"))?,
            goodix_ext_cmd: device.goodixExtCmd.ok_or(missing("goodixExtCmd"))?,
        })
    }
}

// SAFETY: The device is not tied to a thread. `GoodixDevice` exists once per process and is used
// through `&mut self`, so moving it to another thread never shares it.
unsafe impl Send for GoodixDevice {}

impl FingerprintDevice for GoodixDevice {
    fn set_active_group(&mut self, group: u32, store_path: &CStr) -> DeviceResult {
        // SAFETY: `open` created the only `self` after opening the device, `&mut self` makes the
        // call exclusive, and the path is a NUL-terminated string that lives during the call.
        let status =
            unsafe { (self.methods.set_active_group)(self.device(), group, store_path.as_ptr()) };
        DeviceOperation::SetActiveGroup.result(status)
    }

    fn pre_enroll(&mut self) -> u64 {
        // SAFETY: `open` created the only `self` after opening the device, and `&mut self` makes
        // the call exclusive.
        unsafe { (self.methods.pre_enroll)(self.device()) }
    }

    fn enroll(&mut self, token: &LegacyAuthToken, group: u32, timeout_secs: u32) -> DeviceResult {
        let token = module_token(token);
        // SAFETY: `open` created the only `self` after opening the device, `&mut self` makes the
        // call exclusive, and `token` is a live `hw_auth_token_t` during the call.
        let status =
            unsafe { (self.methods.enroll)(self.device(), &raw const token, group, timeout_secs) };
        DeviceOperation::Enroll.result(status)
    }

    fn post_enroll(&mut self) -> DeviceResult {
        // SAFETY: `open` created the only `self` after opening the device, and `&mut self` makes
        // the call exclusive.
        let status = unsafe { (self.methods.post_enroll)(self.device()) };
        DeviceOperation::PostEnroll.result(status)
    }

    fn authenticator_id(&mut self) -> u64 {
        // SAFETY: `open` created the only `self` after opening the device, and `&mut self` makes
        // the call exclusive.
        unsafe { (self.methods.get_authenticator_id)(self.device()) }
    }

    fn cancel(&mut self) -> DeviceResult {
        // SAFETY: `open` created the only `self` after opening the device, and `&mut self` makes
        // the call exclusive.
        let status = unsafe { (self.methods.cancel)(self.device()) };
        DeviceOperation::Cancel.result(status)
    }

    fn enumerate(&mut self) -> DeviceResult {
        // SAFETY: `open` created the only `self` after opening the device, and `&mut self` makes
        // the call exclusive.
        let status = unsafe { (self.methods.enumerate)(self.device()) };
        DeviceOperation::Enumerate.result(status)
    }

    fn remove(&mut self, group: u32, finger: u32) -> DeviceResult {
        // SAFETY: `open` created the only `self` after opening the device, `&mut self` makes the
        // call exclusive, and the arguments are integers.
        let status = unsafe { (self.methods.remove)(self.device(), group, finger) };
        DeviceOperation::Remove.result(status)
    }

    fn authenticate(&mut self, operation_id: u64, group: u32) -> DeviceResult {
        // SAFETY: `open` created the only `self` after opening the device, `&mut self` makes the
        // call exclusive, and the arguments are integers.
        let status = unsafe { (self.methods.authenticate)(self.device(), operation_id, group) };
        DeviceOperation::Authenticate.result(status)
    }

    fn send_ext_command(&mut self, command: ExtCommand) -> DeviceResult {
        let (cmd, param) = match command {
            ExtCommand::FingerDown => (1, 0),
            ExtCommand::FingerUp => (0, 0),
        };
        // SAFETY: `open` created the only `self` after opening the device, `&mut self` makes the
        // call exclusive, and the arguments are integers.
        let status = unsafe { (self.methods.goodix_ext_cmd)(self.device(), cmd, param) };
        DeviceOperation::ExtCommand.result(status)
    }
}

impl Drop for GoodixDevice {
    fn drop(&mut self) {
        // SAFETY: `self` owns the open device, and the device is not used after `close`.
        let status = unsafe { (self.methods.close)(self.device().cast::<hw_device_t>()) };
        if status != 0 {
            error!("Can't close fingerprint module, error: {status}");
        }
    }
}

/// The notify callback of the module. It sends the message to the session loop and returns at
/// once, as the module may call it from within a call to the service.
extern "C" fn notify(message: *const fingerprint_msg_t) {
    // SAFETY: The module passes null or a message that lives during the call.
    let Some(message) = (unsafe { message.as_ref() }) else { return };
    let message = match read_vendor_message(message) {
        Ok(message) => message,
        Err(unknown) => {
            error!("{unknown}");
            return;
        }
    };
    let Some(messages) = VENDOR_MESSAGES.get() else { return };
    if let Err(error) = messages.send(message) {
        error!("{error}");
    }
}

/// The message in `message`.
fn read_vendor_message(message: &fingerprint_msg_t) -> Result<VendorMessage, UnknownMessageType> {
    let data = &message.data;
    Ok(match message.type_ {
        // SAFETY: `fingerprint.h` defines `error` as the member for `FINGERPRINT_ERROR`.
        ERROR => VendorMessage::Error(vendor_error(unsafe { data.error })),
        ACQUIRED => {
            // SAFETY: `fingerprint.h` defines `acquired` as the member for `FINGERPRINT_ACQUIRED`.
            let acquired = unsafe { data.acquired };
            VendorMessage::Acquired(vendor_acquired(acquired.acquired_info))
        }
        TEMPLATE_ENROLLING => {
            // SAFETY: `fingerprint.h` defines `enroll` as the member for
            // `FINGERPRINT_TEMPLATE_ENROLLING`.
            let enroll = unsafe { data.enroll };
            VendorMessage::Enrolling {
                finger: finger(enroll.finger),
                samples_remaining: enroll.samples_remaining,
            }
        }
        TEMPLATE_REMOVED => {
            // SAFETY: `fingerprint.h` defines `removed` as the member for
            // `FINGERPRINT_TEMPLATE_REMOVED`.
            let removed = unsafe { data.removed };
            VendorMessage::Removed {
                finger: finger(removed.finger),
                remaining_templates: removed.remaining_templates,
            }
        }
        AUTHENTICATED => {
            // SAFETY: `fingerprint.h` defines `authenticated` as the member for
            // `FINGERPRINT_AUTHENTICATED`.
            let authenticated = unsafe { data.authenticated };
            VendorMessage::Authenticated {
                finger: finger(authenticated.finger),
                token: service_token(&authenticated.hat),
            }
        }
        TEMPLATE_ENUMERATING => {
            // SAFETY: `fingerprint.h` defines `enumerated` as the member for
            // `FINGERPRINT_TEMPLATE_ENUMERATING`.
            let enumerated = unsafe { data.enumerated };
            VendorMessage::Enumerating {
                finger: finger(enumerated.finger),
                remaining_templates: enumerated.remaining_templates,
            }
        }
        unknown => return Err(UnknownMessageType(unknown)),
    })
}

/// The error for a `fingerprint_error_t`.
fn vendor_error(code: u32) -> VendorError {
    match code {
        ERROR_HW_UNAVAILABLE => VendorError::HwUnavailable,
        ERROR_UNABLE_TO_PROCESS => VendorError::UnableToProcess,
        ERROR_TIMEOUT => VendorError::Timeout,
        ERROR_NO_SPACE => VendorError::NoSpace,
        ERROR_CANCELED => VendorError::Canceled,
        ERROR_UNABLE_TO_REMOVE => VendorError::UnableToRemove,
        ERROR_LOCKOUT => VendorError::Lockout(ERROR_LOCKOUT.cast_signed()),
        code => match i32::try_from(code) {
            Ok(signed) if code >= ERROR_VENDOR_BASE => {
                VendorError::Vendor(signed - ERROR_VENDOR_BASE.cast_signed())
            }
            _ => VendorError::Unknown(code.cast_signed()),
        },
    }
}

/// The capture state for a `fingerprint_acquired_info_t`.
fn vendor_acquired(code: u32) -> VendorAcquired {
    match code {
        ACQUIRED_GOOD => VendorAcquired::Good,
        ACQUIRED_PARTIAL => VendorAcquired::Partial,
        ACQUIRED_INSUFFICIENT => VendorAcquired::Insufficient,
        ACQUIRED_IMAGER_DIRTY => VendorAcquired::ImagerDirty,
        ACQUIRED_TOO_SLOW => VendorAcquired::TooSlow,
        ACQUIRED_TOO_FAST => VendorAcquired::TooFast,
        code => match i32::try_from(code) {
            Ok(signed) if code >= ACQUIRED_VENDOR_BASE => {
                VendorAcquired::Vendor(signed - ACQUIRED_VENDOR_BASE.cast_signed())
            }
            _ => VendorAcquired::Unknown(code.cast_signed()),
        },
    }
}

fn finger(finger: fingerprint_finger_id_t) -> Finger {
    Finger { group: finger.gid, id: finger.fid }
}

/// The token of the module, whose authenticator type and timestamp are in network order.
fn service_token(token: &hw_auth_token_t) -> LegacyAuthToken {
    LegacyAuthToken {
        challenge: token.challenge,
        user_id: token.user_id,
        authenticator_id: token.authenticator_id,
        authenticator_type: u32::from_be(token.authenticator_type),
        timestamp_ms: u64::from_be(token.timestamp),
        hmac: token.hmac,
    }
}

/// The token for the module, with its authenticator type and timestamp in network order.
fn module_token(token: &LegacyAuthToken) -> hw_auth_token_t {
    hw_auth_token_t {
        version: TOKEN_VERSION,
        challenge: token.challenge,
        user_id: token.user_id,
        authenticator_id: token.authenticator_id,
        authenticator_type: token.authenticator_type.to_be(),
        timestamp: token.timestamp_ms.to_be(),
        hmac: token.hmac,
    }
}

#[cfg(test)]
mod tests {
    use android_hardware_biometrics_fingerprint::aidl::android::hardware::biometrics::fingerprint::{
        AcquiredInfo::AcquiredInfo, Error::Error,
    };
    use fingerprint_nothing::{FrameworkAcquired, FrameworkError, HMAC_LEN};
    use legacy_fingerprint::{fingerprint_acquired, fingerprint_msg__bindgen_ty_1};

    use super::*;

    const CPP_HAL_ERRORS: &[(i32, i8, i32)] = &include!("../testdata/cpp_hal_errors.in");
    const CPP_HAL_ACQUIRED: &[(i32, i8, i32)] = &include!("../testdata/cpp_hal_acquired.in");

    #[test]
    fn maps_errors_as_the_cpp_hal() {
        for &(code, error, vendor_code) in CPP_HAL_ERRORS {
            assert_eq!(
                FrameworkError::from(vendor_error(code.cast_unsigned())),
                FrameworkError { error: Error(error), vendor_code },
                "vendor error {code}"
            );
        }
    }

    #[test]
    fn maps_acquired_info_as_the_cpp_hal() {
        for &(code, info, vendor_code) in CPP_HAL_ACQUIRED {
            let acquired = vendor_acquired(code.cast_unsigned());
            let expected = FrameworkAcquired { info: AcquiredInfo(info), vendor_code };
            assert_eq!(FrameworkAcquired::from(acquired), expected, "vendor acquired info {code}");
        }
    }

    #[test]
    fn reads_the_token_of_the_module_in_network_order() {
        let module = hw_auth_token_t {
            version: 0,
            challenge: 1,
            user_id: 2,
            authenticator_id: 3,
            authenticator_type: 2u32.to_be(),
            timestamp: 0x0102u64.to_be(),
            hmac: [7; HMAC_LEN],
        };
        let token = service_token(&module);
        assert_eq!((token.authenticator_type, token.timestamp_ms), (2, 0x0102));
        let back = module_token(&token);
        assert_eq!(
            ({ back.authenticator_type }, { back.timestamp }, back.version),
            (2u32.to_be(), 0x0102u64.to_be(), TOKEN_VERSION)
        );
    }

    #[test]
    fn reads_an_acquired_message_and_rejects_an_unknown_type() {
        let acquired = fingerprint_msg_t {
            type_: ACQUIRED,
            data: fingerprint_msg__bindgen_ty_1 {
                acquired: fingerprint_acquired { acquired_info: ACQUIRED_VENDOR_BASE + 5 },
            },
        };
        assert_eq!(
            read_vendor_message(&acquired),
            Ok(VendorMessage::Acquired(VendorAcquired::Vendor(5)))
        );
        let unknown = fingerprint_msg_t { type_: 2, ..acquired };
        assert_eq!(read_vendor_message(&unknown), Err(UnknownMessageType(2)));
    }
}
