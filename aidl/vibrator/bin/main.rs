// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! Vibrator HAL service of the Nothing Phone (2). It drives the motor through the vendor library
//! `libaacvibrator`.

mod return_code;
mod richtap;

use std::process::ExitCode;

use android_logger::Config;
use binder::ProcessState;
use log::{error, LevelFilter};

use crate::richtap::RichTap;

const LOG_TAG: &str = "android.hardware.vibrator.service.pong";

fn main() -> ExitCode {
    android_logger::init_once(
        Config::default().with_tag(LOG_TAG).with_max_level(LevelFilter::Debug),
    );
    let richtap = match RichTap::open() {
        Ok(richtap) => richtap,
        Err(error) => {
            error!("{error}");
            return ExitCode::FAILURE;
        }
    };
    ProcessState::set_thread_pool_max_thread_count(0);
    if let Err(error) = vibrator_pong::register(richtap) {
        error!("{error}");
        return ExitCode::FAILURE;
    }
    ProcessState::join_thread_pool();
    error!("The binder thread pool stopped");
    ExitCode::FAILURE
}
