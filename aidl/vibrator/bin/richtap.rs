// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! `libaacvibrator.so`, the haptics library of the vendor.
//!
//! `libaacvibrator` is closed and has no documentation, so calling it has no safe form. Its
//! header `aac_vibra_function.h` declares every function used here with integer arguments only,
//! except `aac_vibra_init`, which writes the device type through a pointer. The library stores its
//! state in globals and needs `aac_vibra_init` before every other call.

use std::sync::atomic::{AtomicBool, Ordering};

use aacvibrator::{
    aac_vibra_init, aac_vibra_looper_on, aac_vibra_looper_prebaked_effect, aac_vibra_looper_start,
    aac_vibra_looper_stopPerformHe, aac_vibra_off, aac_vibra_setAmplitude,
};
use log::info;
use vibrator_pong::{Haptics, HapticsError, Level, PlayTime, Prebaked, Timeout};

use crate::return_code::{read_play_time, read_status};

static OPENED: AtomicBool = AtomicBool::new(false);

/// `libaacvibrator` after its start sequence. `open` returns it once per process, so the calls
/// through `&mut self` run one at a time.
pub struct RichTap(());

/// A step of opening `libaacvibrator` that failed.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("libaacvibrator is already open in this process")]
    AlreadyOpen,
    #[error("libaacvibrator cannot initialize, error {0}")]
    Init(i32),
    #[error("cannot set the start level: {0}")]
    SetStartLevel(#[source] HapticsError),
}

impl RichTap {
    /// Initializes `libaacvibrator`, starts its queue and sets the start level.
    ///
    /// # Errors
    ///
    /// The step that failed, or [`OpenError::AlreadyOpen`] if the process opened the library
    /// before.
    pub fn open() -> Result<Self, OpenError> {
        if OPENED.swap(true, Ordering::AcqRel) {
            return Err(OpenError::AlreadyOpen);
        }
        let mut device_type = 0;
        // SAFETY: The pointer refers to a live `u32` for the duration of the call, the type the
        // header declares, and the library does not store the pointer.
        read_status(unsafe { aac_vibra_init(&raw mut device_type) }).map_err(OpenError::Init)?;
        // SAFETY: `aac_vibra_init` above initialized the library, and the function has no
        // parameters.
        unsafe { aac_vibra_looper_start() };
        let mut richtap = Self(());
        richtap.set_amplitude(Level::INITIAL).map_err(OpenError::SetStartLevel)?;
        info!("Initialized RichTap device type {device_type}");
        Ok(richtap)
    }
}

impl Haptics for RichTap {
    fn play_pattern(&mut self, prebaked: Prebaked) -> Result<PlayTime, HapticsError> {
        let (pattern, strength) = (prebaked.pattern.id(), prebaked.strength.value());
        // SAFETY: `open` creates the only `self` of the process after `aac_vibra_init`
        // succeeded, `&mut self` makes the call exclusive, and the arguments are integers.
        read_play_time(unsafe { aac_vibra_looper_prebaked_effect(pattern, strength) })
            .map_err(HapticsError::PlayPattern)
    }

    fn run_for(&mut self, timeout: Timeout) -> Result<PlayTime, HapticsError> {
        // SAFETY: `open` creates the only `self` of the process after `aac_vibra_init`
        // succeeded, `&mut self` makes the call exclusive, and the argument is an integer.
        read_play_time(unsafe { aac_vibra_looper_on(timeout.millis()) })
            .map_err(HapticsError::RunFor)
    }

    fn stop_queue(&mut self) {
        // SAFETY: `open` creates the only `self` of the process after `aac_vibra_init`
        // succeeded, `&mut self` makes the call exclusive, and the function has no parameters.
        let _stopped_anything_unused_by_callers = unsafe { aac_vibra_looper_stopPerformHe() };
    }

    fn off(&mut self) -> Result<(), HapticsError> {
        // SAFETY: `open` creates the only `self` of the process after `aac_vibra_init`
        // succeeded, `&mut self` makes the call exclusive, and the function has no parameters.
        read_status(unsafe { aac_vibra_off() }).map_err(HapticsError::Off)
    }

    fn set_amplitude(&mut self, level: Level) -> Result<(), HapticsError> {
        // SAFETY: `open` creates the only `self` of the process after `aac_vibra_init`
        // succeeded, `&mut self` makes the call exclusive, and the argument is an integer.
        read_status(unsafe { aac_vibra_setAmplitude(level.value()) })
            .map_err(HapticsError::SetAmplitude)
    }
}
