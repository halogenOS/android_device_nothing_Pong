// SPDX-FileCopyrightText: 2025 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The `libaacvibrator` pattern and strength played for each effect of the system.

use std::ops::RangeInclusive;

use android_hardware_vibrator::aidl::android::hardware::vibrator::{
    Effect::Effect, EffectStrength::EffectStrength,
};

/// A prebaked pattern of `libaacvibrator`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    Tick,
    Click,
    HeavyClick,
    DoubleClick,
}

impl Pattern {
    /// The id of the pattern in `libaacvibrator`.
    #[must_use]
    pub const fn id(self) -> u32 {
        match self {
            Self::Tick => 0x3003,
            Self::Click => 0x3008,
            Self::HeavyClick => 0x3007,
            Self::DoubleClick => 0x1001,
        }
    }
}

/// The strength `libaacvibrator` plays a pattern at, with the values of the earlier
/// C++ HAL, `Vibrator.cpp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    Light,
    Medium,
    Strong,
}

impl Strength {
    /// The strength as `libaacvibrator` reads it.
    #[must_use]
    pub const fn value(self) -> i32 {
        match self {
            Self::Light => 69,
            Self::Medium => 100,
            Self::Strong => 150,
        }
    }

    fn from_effect_strength(strength: EffectStrength) -> Option<Self> {
        match strength {
            EffectStrength::LIGHT => Some(Self::Light),
            EffectStrength::MEDIUM => Some(Self::Medium),
            EffectStrength::STRONG => Some(Self::Strong),
            _ => None,
        }
    }
}

/// The patterns an effect plays.
#[derive(Clone, Copy, Debug)]
enum EffectPatterns {
    Fixed(Pattern),
    ByStrength { light: Pattern, medium: Pattern, strong: Pattern },
}

impl EffectPatterns {
    fn for_effect(effect: Effect) -> Option<Self> {
        match effect {
            // `libaacvibrator` plays strengths at two levels only, so the three strengths of a
            // click play three patterns that can be told apart.
            Effect::CLICK => Some(Self::ByStrength {
                light: Pattern::Tick,
                medium: Pattern::Click,
                strong: Pattern::HeavyClick,
            }),
            Effect::DOUBLE_CLICK => Some(Self::Fixed(Pattern::DoubleClick)),
            Effect::TICK | Effect::THUD | Effect::POP => Some(Self::Fixed(Pattern::Tick)),
            Effect::HEAVY_CLICK => Some(Self::Fixed(Pattern::HeavyClick)),
            _ => None,
        }
    }

    const fn pattern_at(self, strength: Strength) -> Pattern {
        match (self, strength) {
            (Self::Fixed(pattern), _)
            | (Self::ByStrength { light: pattern, .. }, Strength::Light)
            | (Self::ByStrength { medium: pattern, .. }, Strength::Medium)
            | (Self::ByStrength { strong: pattern, .. }, Strength::Strong) => pattern,
        }
    }
}

/// A pattern played at a strength.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prebaked {
    /// The `libaacvibrator` pattern that plays.
    pub pattern: Pattern,
    /// The strength the pattern plays at.
    pub strength: Strength,
}

impl Prebaked {
    /// The strong click played for `on()` pulses too short for the motor to reach full
    /// deflection, as the pattern has a tuned attack.
    pub const SHORT_PULSE: Self = Self { pattern: Pattern::HeavyClick, strength: Strength::Strong };

    /// The pattern and strength for `effect` at `strength`, if the HAL supports both.
    #[must_use]
    pub fn for_effect(effect: Effect, strength: EffectStrength) -> Option<Self> {
        let strength = Strength::from_effect_strength(strength)?;
        let patterns = EffectPatterns::for_effect(effect)?;
        Some(Self { pattern: patterns.pattern_at(strength), strength })
    }
}

/// The timeouts of `on()` that play [`Prebaked::SHORT_PULSE`]. The bound is the haptic feel tuned
/// in the earlier C++ HAL (commit e09a714d), not a derived value.
pub const SHORT_PULSE_TIMEOUTS_MS: RangeInclusive<u32> = 1..=30;

/// The effects that play a pattern.
pub fn supported_effects() -> Vec<Effect> {
    Effect::enum_values()
        .into_iter()
        .filter(|&effect| EffectPatterns::for_effect(effect).is_some())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CPP_HAL_PREBAKED: &[(i32, i8, Option<(u32, i32)>)] =
        &include!("../testdata/cpp_hal_prebaked.in");

    fn played(effect: Effect, strength: EffectStrength) -> Option<(u32, i32)> {
        Prebaked::for_effect(effect, strength)
            .map(|prebaked| (prebaked.pattern.id(), prebaked.strength.value()))
    }

    #[test]
    fn plays_what_the_cpp_hal_played_for_every_effect_and_strength() {
        let played: Vec<_> = Effect::enum_values()
            .into_iter()
            .flat_map(|effect| {
                EffectStrength::enum_values()
                    .into_iter()
                    .map(move |strength| (effect.0, strength.0, played(effect, strength)))
            })
            .collect();
        assert_eq!(played, CPP_HAL_PREBAKED);
    }

    #[test]
    fn plays_nothing_for_an_unknown_strength() {
        assert_eq!(played(Effect::CLICK, EffectStrength(3)), None);
        assert_eq!(played(Effect::TICK, EffectStrength(-1)), None);
    }

    #[test]
    fn supports_the_effects_with_a_pattern_in_declaration_order() {
        assert_eq!(
            supported_effects(),
            [
                Effect::CLICK,
                Effect::DOUBLE_CLICK,
                Effect::TICK,
                Effect::THUD,
                Effect::POP,
                Effect::HEAVY_CLICK,
            ]
        );
    }
}
