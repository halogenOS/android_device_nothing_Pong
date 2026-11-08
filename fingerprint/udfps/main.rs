// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! UDFPS extension HAL of the Nothing phones. It moves the touched fingerprint icon into the
//! layer range read by the display driver as a pressed fingerprint sensor.

#![forbid(unsafe_code)]
#![deny(clippy::all, clippy::pedantic, unused_results, clippy::let_underscore_must_use)]

mod extension;

use std::process::ExitCode;

use android_logger::Config;
use binder::{BinderFeatures, ProcessState};
use custom_hardware_biometrics_fingerprint_udfps::aidl::custom::hardware::biometrics::fingerprint::udfps::IUdfpsExtension::{
    BnUdfpsExtension, IUdfpsExtension,
};
use log::{error, LevelFilter};

use crate::extension::UdfpsExtension;

const LOG_TAG: &str = "custom.hardware.biometrics.fingerprint.udfps-service.nothing";

fn main() -> ExitCode {
    android_logger::init_once(
        Config::default().with_tag(LOG_TAG).with_max_level(LevelFilter::Info),
    );
    ProcessState::set_thread_pool_max_thread_count(0);
    let service = BnUdfpsExtension::new_binder(UdfpsExtension, BinderFeatures::default());
    let instance = format!("{}/default", <UdfpsExtension as IUdfpsExtension>::get_descriptor());
    if let Err(code) = binder::add_service(&instance, service.as_binder()) {
        error!("Cannot register {instance}: {code:?}");
        return ExitCode::FAILURE;
    }
    ProcessState::join_thread_pool();
    error!("The binder thread pool stopped");
    ExitCode::FAILURE
}
