// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The LTPO control service called by the system.

use std::{
    sync::{Mutex, PoisonError},
    time::Instant,
};

use binder::{BinderFeatures, Interface};
use custom_hardware_display_ltpo::aidl::custom::hardware::display::ltpo::ILtpoControl::{
    BnLtpoControl, ILtpoControl,
};
use log::info;

use crate::{
    controller::Controller, error::Error, rate_mode::RateMode, refresh_rate::RefreshRate,
    skip_frame_mode::SkipFrameMode,
};

/// Registers the LTPO control service, which sends the calls from the system to `controller`.
pub fn register(controller: Controller<SkipFrameMode>) -> Result<(), Error> {
    let service = BnLtpoControl::new_binder(
        LtpoControl { controller: Mutex::new(controller) },
        BinderFeatures::default(),
    );
    let instance = format!("{}/default", <LtpoControl as ILtpoControl>::get_descriptor());
    binder::add_service(&instance, service.as_binder())
        .map_err(|code| Error::RegisterService(code.into()))?;
    info!("Registered as {instance}");
    Ok(())
}

struct LtpoControl {
    controller: Mutex<Controller<SkipFrameMode>>,
}

impl LtpoControl {
    fn with_controller<T>(&self, call: impl FnOnce(&mut Controller<SkipFrameMode>) -> T) -> T {
        call(&mut self.controller.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn set_target(&self, target_hz: i32) -> RefreshRate {
        self.with_controller(|controller| {
            controller.set_target(target_hz, RateMode::read, Instant::now())
        })
    }
}

impl Interface for LtpoControl {}

impl ILtpoControl for LtpoControl {
    fn setEnabled(&self, enabled: bool) -> binder::Result<()> {
        self.with_controller(|controller| controller.set_enabled(enabled));
        info!("{}", if enabled { "Enabled" } else { "Disabled" });
        Ok(())
    }

    fn onIdle(&self) -> binder::Result<()> {
        let _rate = self.set_target(RefreshRate::IDLE.hz());
        Ok(())
    }

    fn onActive(&self) -> binder::Result<()> {
        let _rate = self.set_target(RefreshRate::FULL.hz());
        Ok(())
    }

    fn getCurrentHz(&self) -> binder::Result<i32> {
        Ok(self.with_controller(|controller| controller.current().hz()))
    }

    fn setTargetHz(&self, target_hz: i32) -> binder::Result<i32> {
        Ok(self.set_target(target_hz).hz())
    }

    fn getSupportedHz(&self) -> binder::Result<Vec<i32>> {
        Ok(RefreshRate::supported_hz())
    }
}
