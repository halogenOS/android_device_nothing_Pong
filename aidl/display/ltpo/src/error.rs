// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The operations of the HAL that can fail.

use std::{io, iter};

use rustutils::android::system_properties::error::PropertyWatcherError;

/// An operation of the HAL that failed, with the error that caused it.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The skip frame mode attribute at this path could not be opened.
    #[error("cannot open {0}")]
    OpenSkipFrameMode(&'static str, #[source] io::Error),
    /// The rate mode property could not be read.
    #[error("cannot read the rate mode")]
    ReadRateMode(#[source] PropertyWatcherError),
    /// The rate mode property is not set.
    #[error("the rate mode is not set")]
    RateModeUnset,
    /// The rate mode property contains a mode unknown to the HAL.
    #[error("the rate mode {0:?} is unknown")]
    UnknownRateMode(String),
    /// The service manager returned an error for the service.
    #[error("cannot register the service")]
    RegisterService(#[source] binder::Status),
    /// The binder thread pool stopped, which happens only on an error from the binder driver.
    #[error("the binder thread pool stopped")]
    ThreadPoolExited,
}

impl Error {
    /// The error followed by every error that caused it, for the log.
    pub fn describe(&self) -> String {
        iter::successors(Some(self as &dyn std::error::Error), |error| error.source())
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(": ")
    }
}
