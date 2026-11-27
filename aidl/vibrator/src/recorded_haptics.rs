// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! A [`Haptics`] for tests, which records its calls.

use crate::{
    amplitude::Level,
    effect::{Pattern, Prebaked},
    haptics::{Haptics, HapticsError, PlayTime, Timeout},
};

/// The play time of every request the recording plays.
pub const PLAY_TIME: PlayTime = PlayTime::from_millis(18);

#[derive(Debug, PartialEq, Eq)]
pub enum Call {
    PlayPattern(Pattern),
    RunFor(Timeout),
    StopQueue,
    Off,
    SetAmplitude(Level),
}

#[derive(Default)]
pub struct RecordedHaptics {
    pub calls: Vec<Call>,
    pub fails_patterns: bool,
    pub fails_off: bool,
}

impl Haptics for RecordedHaptics {
    fn play_pattern(&mut self, prebaked: Prebaked) -> Result<PlayTime, HapticsError> {
        self.calls.push(Call::PlayPattern(prebaked.pattern));
        if self.fails_patterns {
            Err(HapticsError::PlayPattern(-1))
        } else {
            Ok(PLAY_TIME)
        }
    }

    fn run_for(&mut self, timeout: Timeout) -> Result<PlayTime, HapticsError> {
        self.calls.push(Call::RunFor(timeout));
        Ok(PLAY_TIME)
    }

    fn stop_queue(&mut self) {
        self.calls.push(Call::StopQueue);
    }

    fn off(&mut self) -> Result<(), HapticsError> {
        self.calls.push(Call::Off);
        if self.fails_off {
            Err(HapticsError::Off(-1))
        } else {
            Ok(())
        }
    }

    fn set_amplitude(&mut self, level: Level) -> Result<(), HapticsError> {
        self.calls.push(Call::SetAmplitude(level));
        Ok(())
    }
}
