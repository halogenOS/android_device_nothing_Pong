// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The skip frame mode of the panel driver, which sets the refresh rate of the panel.

use std::{
    fs::{File, OpenOptions},
    io,
    os::unix::fs::FileExt,
};

use crate::{controller::Panel, error::Error, refresh_rate::RefreshRate};

const PATH: &str = "/sys/panel_feature/skip_frame_mode";

/// The skip frame mode attribute, open for writing.
pub struct SkipFrameMode(File);

impl SkipFrameMode {
    pub fn open() -> Result<Self, Error> {
        OpenOptions::new()
            .write(true)
            .open(PATH)
            .map(Self)
            .map_err(|error| Error::OpenSkipFrameMode(PATH, error))
    }
}

impl Panel for SkipFrameMode {
    fn select(&self, rate: RefreshRate) -> io::Result<()> {
        self.0.write_all_at(index(rate).to_string().as_bytes(), 0)
    }
}

/// The skip frame mode index that selects `rate`: the no-dimming steps of the NT37705, and 16 for
/// skip frame mode off.
const fn index(rate: RefreshRate) -> u8 {
    match rate {
        RefreshRate::Hz1 => 11,
        RefreshRate::Hz10 => 10,
        RefreshRate::Hz24 => 9,
        RefreshRate::Hz30 => 8,
        RefreshRate::Hz60 => 7,
        RefreshRate::Hz120 => 16,
    }
}
