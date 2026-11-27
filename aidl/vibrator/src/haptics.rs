// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! `libaacvibrator` as the service uses it.

use std::{num::TryFromIntError, time::Duration};

use crate::{amplitude::Level, effect::Prebaked};

/// `libaacvibrator`, which plays patterns and timed vibrations one after another from a queue.
pub trait Haptics: Send {
    /// # Errors
    ///
    /// [`HapticsError::PlayPattern`] if `libaacvibrator` cannot play the pattern.
    fn play_pattern(&mut self, prebaked: Prebaked) -> Result<PlayTime, HapticsError>;

    /// Queues a vibration for `timeout`.
    ///
    /// # Errors
    ///
    /// [`HapticsError::RunFor`] if `libaacvibrator` cannot vibrate for `timeout`.
    fn run_for(&mut self, timeout: Timeout) -> Result<PlayTime, HapticsError>;

    /// Stops the playing vibration and discards the queued ones.
    fn stop_queue(&mut self);

    /// Turns the motor off.
    ///
    /// # Errors
    ///
    /// [`HapticsError::Off`] if `libaacvibrator` cannot turn the motor off.
    fn off(&mut self) -> Result<(), HapticsError>;

    /// Sets the level the motor vibrates at.
    ///
    /// # Errors
    ///
    /// [`HapticsError::SetAmplitude`] if `libaacvibrator` cannot set the level.
    fn set_amplitude(&mut self, level: Level) -> Result<(), HapticsError>;
}

/// A call of `libaacvibrator` that failed, with the error code it returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HapticsError {
    /// Playing a prebaked pattern failed.
    #[error("libaacvibrator cannot play the pattern, error {0}")]
    PlayPattern(i32),
    /// Vibrating for a timeout failed.
    #[error("libaacvibrator cannot vibrate for the timeout, error {0}")]
    RunFor(i32),
    /// Turning the motor off failed.
    #[error("libaacvibrator cannot turn the motor off, error {0}")]
    Off(i32),
    /// Setting the amplitude level failed.
    #[error("libaacvibrator cannot set the amplitude, error {0}")]
    SetAmplitude(i32),
}

/// How long `on()` vibrates, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeout(u32);

impl Timeout {
    /// The timeout of `millis` milliseconds.
    ///
    /// # Errors
    ///
    /// The failed conversion, if `millis` is negative.
    pub fn from_millis(millis: i32) -> Result<Self, TryFromIntError> {
        u32::try_from(millis).map(Self)
    }

    /// The timeout in milliseconds, as `libaacvibrator` takes it.
    #[must_use]
    pub const fn millis(self) -> u32 {
        self.0
    }
}

/// How long `libaacvibrator` plays a request, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayTime(u32);

impl PlayTime {
    /// The play time of `millis` milliseconds.
    #[must_use]
    pub const fn from_millis(millis: u32) -> Self {
        Self(millis)
    }

    /// The play time in milliseconds, as the binder reply of `perform()` carries it.
    ///
    /// # Errors
    ///
    /// The failed conversion, if the play time exceeds `i32::MAX` milliseconds.
    pub fn millis(self) -> Result<i32, TryFromIntError> {
        i32::try_from(self.0)
    }

    /// The play time as a duration, after which the completion callback runs.
    #[must_use]
    pub fn duration(self) -> Duration {
        Duration::from_millis(self.0.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_negative_timeouts() {
        assert_eq!(Timeout::from_millis(0).map(Timeout::millis), Ok(0));
        assert!(Timeout::from_millis(-1).is_err());
    }

    #[test]
    fn converts_play_times_without_loss() {
        let play_time = PlayTime::from_millis(18);
        assert_eq!(play_time.millis(), Ok(18));
        assert_eq!(play_time.duration(), Duration::from_millis(18));
        assert!(PlayTime::from_millis(u32::MAX).millis().is_err());
    }
}
