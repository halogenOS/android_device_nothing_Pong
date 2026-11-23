// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The HAL module seen by the camera provider. It is a copy of the vendor module with three entry
//! points replaced: `open` and the `close` of each opened device, so the module knows which
//! cameras are open, and `set_callbacks`, so it can forward each torch status reported by the
//! vendor HAL.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, CStr, CString};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use camera_hal::{
    camera_module_callbacks_t, hw_device_t, hw_module_methods_t, hw_module_t,
    torch_mode_status_TORCH_MODE_STATUS_AVAILABLE_OFF as AVAILABLE_OFF,
    torch_mode_status_TORCH_MODE_STATUS_AVAILABLE_ON as AVAILABLE_ON,
    torch_mode_status_TORCH_MODE_STATUS_NOT_AVAILABLE as NOT_AVAILABLE,
};
use log::{error, info, warn};

use crate::metadata::logical_cameras;
use crate::torch::{LogicalCameras, TorchStatus, TorchTracker};
use crate::vendor::{Vendor, VendorModule, VENDOR_MODULE};

const LOG_TAG: &str = "camera.pong";

/// The module read by `hw_get_module`. It is filled from the vendor module when this library is
/// loaded, before the loader reads it.
#[no_mangle]
// SAFETY: the symbol has to be a mutable static: the module loader writes the `dso` field of the
// struct, and `load` fills the struct before the loader reads it. Rust code never takes a reference
// to it.
pub static mut HMI: VendorModule = VendorModule::EMPTY;

/// Runs `load` when the library is loaded. Test binaries leave it out of `.init_array`, as they
/// have no vendor HAL to load.
#[used]
#[cfg_attr(not(test), link_section = ".init_array")]
static LOAD_ON_DLOPEN: extern "C" fn() = load;

static METHODS: hw_module_methods_t = hw_module_methods_t { open: Some(open_device) };

static CALLBACKS: camera_module_callbacks_t = camera_module_callbacks_t {
    camera_device_status_change: Some(camera_device_status_change),
    torch_mode_status_change: Some(torch_mode_status_change),
};

static WRAPPER: OnceLock<Wrapper> = OnceLock::new();

struct Wrapper {
    vendor: Vendor,
    provider: Mutex<Option<Provider>>,
    logical: OnceLock<LogicalCameras>,
    torch: Mutex<TorchTracker>,
    /// Every device opened through this module, by its address.
    devices: Mutex<HashMap<usize, Device>>,
}

/// The callbacks of the camera provider, valid until the next `set_callbacks`.
#[derive(Clone, Copy)]
struct Provider(*const camera_module_callbacks_t);

// SAFETY: the provider callbacks are thread-safe: the vendor HAL calls them from its own threads.
// The pointer itself is only copied between threads, never written through.
unsafe impl Send for Provider {}

struct Device {
    camera: String,
    close: unsafe extern "C" fn(*mut hw_device_t) -> c_int,
    /// Whether the device is open, until the vendor HAL has closed it.
    open: bool,
}

impl TryFrom<c_int> for TorchStatus {
    type Error = c_int;

    fn try_from(status: c_int) -> Result<Self, c_int> {
        match status.cast_unsigned() {
            NOT_AVAILABLE => Ok(Self::NotAvailable),
            AVAILABLE_OFF => Ok(Self::AvailableOff),
            AVAILABLE_ON => Ok(Self::AvailableOn),
            _ => Err(status),
        }
    }
}

impl From<TorchStatus> for c_int {
    fn from(status: TorchStatus) -> Self {
        match status {
            TorchStatus::NotAvailable => NOT_AVAILABLE,
            TorchStatus::AvailableOff => AVAILABLE_OFF,
            TorchStatus::AvailableOn => AVAILABLE_ON,
        }
        .cast_signed()
    }
}

/// Loads the vendor module and fills `HMI` from it. Without the vendor module the camera cannot
/// work, and an empty `HMI` would crash the provider at a later call. A failure therefore aborts,
/// with its cause in the log.
extern "C" fn load() {
    android_logger::init_once(android_logger::Config::default().with_tag(LOG_TAG).with_max_level(log::LevelFilter::Info));
    let vendor = match Vendor::load() {
        Ok(vendor) => vendor,
        Err(e) => {
            error!("{e}");
            std::process::abort();
        }
    };
    let mut module = vendor.copy();
    module.module.common.methods = std::ptr::from_ref(&METHODS).cast_mut();
    module.module.set_callbacks = Some(set_callbacks);
    // SAFETY: `load` runs once from `.init_array` while this library is being loaded, before
    // `dlopen` returns to the module loader. Until then only `load` accesses `HMI`.
    unsafe { std::ptr::addr_of_mut!(HMI).write(module) };
    let wrapper = Wrapper {
        vendor,
        provider: Mutex::new(None),
        logical: OnceLock::new(),
        torch: Mutex::new(TorchTracker::default()),
        devices: Mutex::new(HashMap::new()),
    };
    let _ = WRAPPER.get_or_init(|| wrapper);
    info!("Wrapping {}", VENDOR_MODULE.to_string_lossy());
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// # Safety
///
/// `callbacks` is null or points to callbacks that are valid until the next call.
unsafe extern "C" fn set_callbacks(callbacks: *const camera_module_callbacks_t) -> c_int {
    let Some(wrapper) = WRAPPER.get() else { return -libc::ENODEV };
    let _ = wrapper.logical.get_or_init(|| logical_cameras(wrapper.vendor.module()));
    *lock(&wrapper.provider) = (!callbacks.is_null()).then_some(Provider(callbacks));
    let Some(set) = wrapper.vendor.module().set_callbacks else { return -libc::ENODEV };
    let ours = if callbacks.is_null() { std::ptr::null() } else { std::ptr::from_ref(&CALLBACKS) };
    // SAFETY: `ours` is null or the static `CALLBACKS`, valid for the whole process.
    unsafe { set(ours) }
}

/// # Safety
///
/// Called by the vendor HAL with a camera id and a status, as `camera_device_status_change`.
unsafe extern "C" fn camera_device_status_change(_: *const camera_module_callbacks_t, camera: c_int, status: c_int) {
    let Some(provider) = WRAPPER.get().and_then(|wrapper| *lock(&wrapper.provider)) else { return };
    // SAFETY: `provider` points to the callbacks handed to `set_callbacks`, see `Provider`.
    if let Some(forward) = unsafe { (*provider.0).camera_device_status_change } {
        // SAFETY: the provider callback is called with its own callbacks struct and with the
        // arguments given to this callback by the vendor HAL.
        unsafe { forward(provider.0, camera, status) };
    }
}

/// # Safety
///
/// Called by the vendor HAL with a NUL-terminated camera id and a status, as
/// `torch_mode_status_change`.
unsafe extern "C" fn torch_mode_status_change(_: *const camera_module_callbacks_t, camera: *const c_char, status: c_int) {
    let Some(wrapper) = WRAPPER.get() else { return };
    let Some(provider) = *lock(&wrapper.provider) else { return };
    // SAFETY: `provider` points to the callbacks handed to `set_callbacks`, see `Provider`.
    let Some(forward) = (unsafe { (*provider.0).torch_mode_status_change }) else { return };
    // The tracker stays locked until every status of this report reached the provider, so a
    // report from another thread cannot pass between them.
    let mut torch = lock(&wrapper.torch);
    // SAFETY: the provider callback is called with its own callbacks struct and with the
    // arguments given to this callback by the vendor HAL.
    unsafe { forward(provider.0, camera, status) };

    // SAFETY: the vendor HAL passes a NUL-terminated camera id, valid during the callback.
    let camera = unsafe { CStr::from_ptr(camera) }.to_string_lossy();
    let Ok(status) = TorchStatus::try_from(status) else {
        warn!("Unknown torch status {status} for camera {camera}");
        return;
    };
    let Some(logical) = wrapper.logical.get() else { return };
    let open: HashSet<String> = lock(&wrapper.devices).values().filter(|device| device.open).map(|device| device.camera.clone()).collect();
    for (id, status) in torch.report(&camera, status, logical, |id| open.contains(id)) {
        info!("Torch of camera {id} is available again, as every physical camera in it is");
        let Ok(id) = CString::new(id).inspect_err(|e| error!("Camera id {e} cannot be passed to C")) else {
            continue;
        };
        // SAFETY: as above, with a NUL-terminated id that is valid until the call returns.
        unsafe { forward(provider.0, id.as_ptr(), status.into()) };
    }
}

/// # Safety
///
/// Called by the camera provider as `hw_module_methods_t::open`, with a NUL-terminated camera id
/// and a writable device pointer.
unsafe extern "C" fn open_device(_: *const hw_module_t, id: *const c_char, device: *mut *mut hw_device_t) -> c_int {
    let Some(wrapper) = WRAPPER.get() else { return -libc::ENODEV };
    let common = &wrapper.vendor.module().common;
    // SAFETY: `methods` of the vendor module points to its static methods.
    let Some(open) = (unsafe { (*common.methods).open }) else { return -libc::ENODEV };
    // SAFETY: the vendor HAL opens the device with its own module and the caller's arguments.
    let result = unsafe { open(common, id, device) };
    if result != 0 {
        return result;
    }
    // SAFETY: on success, the vendor HAL stored a valid device in `*device`.
    let opened = unsafe { *device };
    // SAFETY: `id` is the NUL-terminated id the caller passed.
    let camera = unsafe { CStr::from_ptr(id) }.to_string_lossy().into_owned();
    let mut devices = lock(&wrapper.devices);
    // A device struct used again by the vendor HAL may still have `close_device` as its `close`,
    // so the close function of the vendor HAL is taken from the earlier record of the struct.
    let close = match devices.get(&opened.addr()) {
        Some(earlier) => Some(earlier.close),
        // SAFETY: `opened` is the device just opened, owned by the vendor HAL until it is closed.
        None => unsafe { (*opened).close },
    };
    let Some(close) = close else { return result };
    // SAFETY: the device struct is writable memory of the vendor HAL. Its `close` is replaced
    // before the device is handed to the provider. Every close then goes through `close_device`.
    unsafe { (*opened).close = Some(close_device) };
    let _ = devices.insert(opened.addr(), Device { camera, close, open: true });
    result
}

/// # Safety
///
/// Called by the camera provider with a device returned by `open_device`.
unsafe extern "C" fn close_device(device: *mut hw_device_t) -> c_int {
    let Some(wrapper) = WRAPPER.get() else { return -libc::EINVAL };
    let Some(close) = lock(&wrapper.devices).get(&device.addr()).map(|known| known.close) else {
        error!("The provider closes a device that was not opened through this module");
        return -libc::EINVAL;
    };
    // The vendor HAL reports torch statuses while the camera closes. The camera still counts as
    // open then, since cameraserver reports the torch of a camera it closes by itself.
    // SAFETY: `close` is the function the vendor HAL set for this device.
    let result = unsafe { close(device) };
    if let Some(known) = lock(&wrapper.devices).get_mut(&device.addr()) {
        known.open = false;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_torch_status_of_the_hal_converts_both_ways() {
        for status in [TorchStatus::NotAvailable, TorchStatus::AvailableOff, TorchStatus::AvailableOn] {
            assert_eq!(TorchStatus::try_from(c_int::from(status)), Ok(status));
        }
    }

    #[test]
    fn an_unknown_torch_status_is_kept_as_unknown() {
        assert_eq!(TorchStatus::try_from(7), Err(7));
        assert_eq!(TorchStatus::try_from(-1), Err(-1));
    }
}
