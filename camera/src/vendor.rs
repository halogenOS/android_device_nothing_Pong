// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The HAL module of the vendor, loaded from `camera.qcom.so`.

use std::ffi::{c_void, CStr, CString};
use std::fmt;

use camera_hal::camera_module_t;

pub const VENDOR_MODULE: &CStr = c"/vendor/lib64/hw/camera.qcom.so";
const MODULE_SYMBOL: &CStr = c"HMI";

/// The module struct of the vendor HAL. The `HMI` symbol of `camera.qcom.so` in Nothing OS
/// B4.1-261014 is 360 bytes long: the vendor puts two more function pointers after the 344 bytes
/// of `camera_module_t`. The whole struct is copied.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct VendorModule {
    pub module: camera_module_t,
    _vendor_functions: [*mut c_void; 2],
}

const _: () = assert!(std::mem::size_of::<VendorModule>() == 360);

impl VendorModule {
    pub const EMPTY: Self = Self {
        // SAFETY: an all-zero `camera_module_t` is valid: it contains integers, null pointers and
        // `None` function pointers only.
        module: unsafe { std::mem::zeroed() },
        _vendor_functions: [std::ptr::null_mut(); 2],
    };
}

/// The module of the vendor HAL, loaded once and never unloaded.
pub struct Vendor(&'static VendorModule);

// SAFETY: the vendor module struct is never written after the vendor HAL is loaded. The functions
// of the vendor module are safe to call from any thread, as the camera provider does.
unsafe impl Sync for Vendor {}
// SAFETY: see `Sync` above. The reference is valid on every thread, since the HAL is never unloaded.
unsafe impl Send for Vendor {}

#[derive(Debug)]
pub enum LoadError {
    Open(DlError),
    Symbol(DlError),
}

/// The message returned by `dlerror`.
#[derive(Debug)]
pub struct DlError(CString);

impl Vendor {
    pub fn load() -> Result<Self, LoadError> {
        // SAFETY: `VENDOR_MODULE` is a NUL-terminated path. Loading the vendor HAL runs its
        // constructors, as `hw_get_module` would.
        let handle = unsafe { libc::dlopen(VENDOR_MODULE.as_ptr(), libc::RTLD_NOW) };
        if handle.is_null() {
            return Err(LoadError::Open(DlError::last()));
        }
        // SAFETY: `handle` is an open library handle, valid for the life of the process.
        let symbol = unsafe { libc::dlsym(handle, MODULE_SYMBOL.as_ptr()) };
        if symbol.is_null() {
            return Err(LoadError::Symbol(DlError::last()));
        }
        // SAFETY: `HMI` of the vendor HAL is a `VendorModule` (see its documentation). The library
        // is never closed, so the struct is valid for the life of the process. The vendor HAL does
        // not change it after loading.
        Ok(Self(unsafe { &*symbol.cast::<VendorModule>() }))
    }

    pub fn copy(&self) -> VendorModule {
        *self.0
    }

    pub fn module(&self) -> &camera_module_t {
        &self.0.module
    }
}

impl DlError {
    fn last() -> Self {
        // SAFETY: `dlerror` returns null or a NUL-terminated string valid until the next `dl` call
        // on this thread. It is copied right away.
        let message = unsafe { libc::dlerror() };
        if message.is_null() {
            return Self(CString::default());
        }
        // SAFETY: `message` is a non-null NUL-terminated string, see above.
        Self(unsafe { CStr::from_ptr(message) }.to_owned())
    }
}

impl fmt::Display for DlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_string_lossy())
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(cause) => write!(f, "cannot open {}: {cause}", VENDOR_MODULE.to_string_lossy()),
            Self::Symbol(cause) => {
                write!(f, "{} does not export the symbol {}: {cause}", VENDOR_MODULE.to_string_lossy(), MODULE_SYMBOL.to_string_lossy())
            }
        }
    }
}

impl std::error::Error for DlError {}

impl std::error::Error for LoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Open(cause) | Self::Symbol(cause) => Some(cause),
        }
    }
}
