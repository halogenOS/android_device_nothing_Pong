// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! Charge limit HAL of the Nothing Phone (2).

#![forbid(unsafe_code)]
#![deny(clippy::all, clippy::pedantic, unused_results, clippy::let_underscore_must_use)]

mod charger;
mod receiver;

use std::process::ExitCode;

use crate::charger::PongCharger;

fn main() -> ExitCode {
    charge_limit_hal::serve(PongCharger::new())
}
