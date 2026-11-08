// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! LTPO control HAL of the Nothing Phone (2). It lowers the refresh rate of the NT37705 panel
//! through the skip frame mode of the panel driver when the system reports the screen as idle.

#![forbid(unsafe_code)]
#![deny(clippy::all, clippy::pedantic, unused_results, clippy::let_underscore_must_use)]

mod controller;
mod error;
mod rate_mode;
mod refresh_rate;
mod service;
mod skip_frame_mode;

use std::process::ExitCode;

use android_logger::Config;
use binder::ProcessState;
use log::{error, info, LevelFilter};

use crate::{controller::Controller, error::Error, skip_frame_mode::SkipFrameMode};

const LOG_TAG: &str = "custom.hardware.display.ltpo-service.pong";

fn main() -> ExitCode {
    android_logger::init_once(
        Config::default().with_tag(LOG_TAG).with_max_level(LevelFilter::Info),
    );
    let Err(error) = run();
    error!("{}", error.describe());
    ExitCode::FAILURE
}

fn run() -> Result<std::convert::Infallible, Error> {
    // Without the skip frame mode, the service still registers and returns the full rate.
    let panel = SkipFrameMode::open()
        .inspect(|_| info!("Initialized for NT37705"))
        .inspect_err(|error| error!("{}", error.describe()))
        .ok();
    ProcessState::set_thread_pool_max_thread_count(1);
    ProcessState::start_thread_pool();
    service::register(Controller::new(panel))?;
    ProcessState::join_thread_pool();
    Err(Error::ThreadPoolExited)
}
