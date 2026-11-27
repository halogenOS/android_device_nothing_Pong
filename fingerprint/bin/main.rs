// SPDX-FileCopyrightText: 2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! Fingerprint HAL service for the Nothing Phone (2). It drives the legacy `Goodix` fingerprint
//! module from the vendor.

mod goodix;

use std::process::ExitCode;

use android_logger::Config;
use binder::ProcessState;
use fingerprint_nothing::Inbox;
use log::{error, LevelFilter};

use crate::goodix::GoodixDevice;

const LOG_TAG: &str = "android.hardware.biometrics.fingerprint-service.nothing";

fn main() -> ExitCode {
    android_logger::init_once(
        Config::default().with_tag(LOG_TAG).with_max_level(LevelFilter::Debug),
    );
    ProcessState::set_thread_pool_max_thread_count(0);
    let inbox = match Inbox::new() {
        Ok(inbox) => inbox,
        Err(errno) => {
            error!("Cannot create the input signal of the session loop: {errno}");
            return ExitCode::FAILURE;
        }
    };
    let device = match GoodixDevice::open(inbox.vendor_message_sender()) {
        Ok(device) => device,
        Err(error) => {
            error!("{error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = fingerprint_nothing::register(device, inbox) {
        error!("{error}");
        return ExitCode::FAILURE;
    }
    ProcessState::join_thread_pool();
    error!("The binder thread pool stopped");
    ExitCode::FAILURE
}
