// SPDX-FileCopyrightText: 2025 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The requests of the system as `libaacvibrator` plays them.

use std::time::Instant;

use log::{debug, warn};

use crate::{
    amplitude::Level,
    burst::{BurstTracker, QueuedPatterns},
    effect::{Prebaked, SHORT_PULSE_TIMEOUTS_MS},
    haptics::{Haptics, HapticsError, PlayTime, Timeout},
};

/// The motor and the last request sent to it.
pub struct Controller<H> {
    haptics: H,
    last_request: Option<Request>,
    bursts: BurstTracker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Timed,
    Prebaked,
    Amplitude,
}

impl<H: Haptics> Controller<H> {
    pub fn new(haptics: H) -> Self {
        Self { haptics, last_request: None, bursts: BurstTracker::default() }
    }

    pub fn on(&mut self, timeout: Timeout) -> Result<PlayTime, HapticsError> {
        debug!("on({timeout:?}) after {:?}", self.last_request);
        if SHORT_PULSE_TIMEOUTS_MS.contains(&timeout.millis()) {
            match self.play(Prebaked::SHORT_PULSE) {
                Ok(play_time) => return Ok(play_time),
                Err(error) => warn!("{error}, vibrating for the timeout instead"),
            }
        }
        let play_time = self.haptics.run_for(timeout)?;
        self.last_request = Some(Request::Timed);
        Ok(play_time)
    }

    pub fn perform(&mut self, prebaked: Prebaked, now: Instant) -> Result<PlayTime, HapticsError> {
        debug!("Performing {prebaked:?} after {:?}", self.last_request);
        if self.last_request == Some(Request::Amplitude) {
            self.haptics.set_amplitude(Level::FULL)?;
        }
        if self.bursts.record_perform(now) == QueuedPatterns::Discard {
            self.haptics.stop_queue();
        }
        self.play(prebaked)
    }

    pub fn off(&mut self) -> Result<(), HapticsError> {
        debug!("off() after {:?}", self.last_request);
        self.haptics.stop_queue();
        self.haptics.off()
    }

    pub fn set_amplitude(&mut self, level: Level) -> Result<(), HapticsError> {
        debug!("Setting the amplitude to {level:?} after {:?}", self.last_request);
        self.haptics.set_amplitude(level)?;
        self.last_request = Some(Request::Amplitude);
        Ok(())
    }

    fn play(&mut self, prebaked: Prebaked) -> Result<PlayTime, HapticsError> {
        let play_time = self.haptics.play_pattern(prebaked)?;
        self.last_request = Some(Request::Prebaked);
        Ok(play_time)
    }
}

#[cfg(test)]
mod tests {
    use android_hardware_vibrator::aidl::android::hardware::vibrator::{
        Effect::Effect, EffectStrength::EffectStrength,
    };

    use super::*;
    use crate::{
        amplitude::Amplitude,
        effect::Pattern,
        recorded_haptics::{Call, RecordedHaptics, PLAY_TIME},
    };

    fn click() -> Prebaked {
        Prebaked::for_effect(Effect::CLICK, EffectStrength::MEDIUM).expect("a click plays")
    }

    fn timeout(millis: i32) -> Timeout {
        Timeout::from_millis(millis).expect("the timeout is not negative")
    }

    #[test]
    fn stops_the_queue_before_turning_the_motor_off() {
        let mut controller = Controller::new(RecordedHaptics::default());
        assert_eq!(controller.off(), Ok(()));
        assert_eq!(controller.haptics.calls, [Call::StopQueue, Call::Off]);
    }

    #[test]
    fn restores_the_full_amplitude_only_after_streamed_amplitudes() {
        let mut controller = Controller::new(RecordedHaptics::default());
        let start = Instant::now();
        let streamed = Amplitude::new(0.25).expect("0.25 is an amplitude").level();
        assert_eq!(controller.set_amplitude(streamed), Ok(()));
        assert_eq!(controller.perform(click(), start), Ok(PLAY_TIME));
        assert_eq!(controller.perform(click(), start), Ok(PLAY_TIME));
        assert_eq!(
            controller.haptics.calls,
            [
                Call::SetAmplitude(streamed),
                Call::SetAmplitude(Level::FULL),
                Call::PlayPattern(Pattern::Click),
                Call::PlayPattern(Pattern::Click),
            ]
        );
    }

    #[test]
    fn plays_short_pulses_as_a_strong_click() {
        let mut controller = Controller::new(RecordedHaptics::default());
        for millis in [0, 1, 30, 31] {
            assert_eq!(controller.on(timeout(millis)), Ok(PLAY_TIME));
        }
        assert_eq!(
            controller.haptics.calls,
            [
                Call::RunFor(timeout(0)),
                Call::PlayPattern(Pattern::HeavyClick),
                Call::PlayPattern(Pattern::HeavyClick),
                Call::RunFor(timeout(31)),
            ]
        );
    }

    #[test]
    fn vibrates_for_a_short_pulse_the_library_cannot_play_as_a_click() {
        let mut controller =
            Controller::new(RecordedHaptics { fails_patterns: true, ..RecordedHaptics::default() });
        assert_eq!(controller.on(timeout(10)), Ok(PLAY_TIME));
        assert_eq!(
            controller.haptics.calls,
            [Call::PlayPattern(Pattern::HeavyClick), Call::RunFor(timeout(10))]
        );
    }
}
