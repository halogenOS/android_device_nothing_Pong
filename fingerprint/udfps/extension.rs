// SPDX-FileCopyrightText: 2022-2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The layer order and buffer usage of the fingerprint icon.

use binder::Interface;
use custom_hardware_biometrics_fingerprint_udfps::aidl::custom::hardware::biometrics::fingerprint::udfps::IUdfpsExtension::IUdfpsExtension;
use sde_drm::FOD_PRESSED_LAYER_ZORDER;

pub struct UdfpsExtension;

impl Interface for UdfpsExtension {}

impl IUdfpsExtension for UdfpsExtension {
    fn getUdfpsDimZOrder(&self, z: i32) -> binder::Result<i32> {
        Ok(z)
    }

    fn getUdfpsZOrder(&self, z: i32, touched: bool) -> binder::Result<i32> {
        // The z-order travels as an AIDL int, and the driver reads the same 32 bits.
        Ok(if touched { z | FOD_PRESSED_LAYER_ZORDER.cast_signed() } else { z })
    }

    fn getUdfpsUsageBits(&self, usage_bits: i64, _touched: bool) -> binder::Result<i64> {
        Ok(usage_bits)
    }
}
