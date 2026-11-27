// SPDX-FileCopyrightText: 2025 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The amplitudes the system streams and the levels `libaacvibrator` vibrates at.

use num_traits::ToPrimitive;

/// A level `libaacvibrator` vibrates at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level(u8);

impl Level {
    /// The level set at start, taken from the earlier C++ HAL, `Vibrator.cpp`.
    pub const INITIAL: Self = Self(0x7F);

    /// The level patterns play at after the system streamed amplitudes, taken from the earlier
    /// C++ HAL, `Vibrator.cpp`.
    pub const FULL: Self = Self(u8::MAX);

    /// The level as `libaacvibrator` reads it.
    #[must_use]
    pub const fn value(self) -> u8 {
        self.0
    }
}

/// An amplitude of `IVibrator.setAmplitude`: above 0 and at most 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Amplitude(f32);

impl Amplitude {
    pub fn new(value: f32) -> Option<Self> {
        (value > 0.0 && value <= 1.0).then_some(Self(value))
    }

    /// The amplitude scaled to the levels and truncated.
    pub fn level(self) -> Level {
        let scaled = self.0 * f32::from(u8::MAX);
        Level(scaled.to_u8().expect("an amplitude in (0, 1] scales to a level"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level_for(amplitude: f32) -> Option<u8> {
        Amplitude::new(amplitude).map(|amplitude| amplitude.level().value())
    }

    #[test]
    fn scales_the_highest_amplitude_to_the_highest_level() {
        assert_eq!(level_for(1.0), Some(0xFF));
    }

    #[test]
    fn truncates_scaled_amplitudes_between_two_levels() {
        assert_eq!(level_for(f32::MIN_POSITIVE), Some(0));
        assert_eq!(level_for(0.5), Some(127));
        assert_eq!(level_for(0.3), Some(76));
        assert_eq!(level_for(0.999), Some(254));
    }

    #[test]
    fn rejects_amplitudes_outside_the_range() {
        assert_eq!(level_for(0.0), None);
        assert_eq!(level_for(-0.1), None);
        assert_eq!(level_for(1.1), None);
        assert_eq!(level_for(f32::NAN), None);
    }
}
