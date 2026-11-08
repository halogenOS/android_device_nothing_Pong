// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The refresh rates of the NT37705 panel.

/// A refresh rate of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshRate {
    Hz1,
    Hz10,
    Hz24,
    Hz30,
    Hz60,
    Hz120,
}

impl RefreshRate {
    /// The rate for an idle screen.
    pub const IDLE: Self = Self::Hz1;

    /// The highest rate of the panel.
    pub const FULL: Self = Self::Hz120;

    const ALL: [Self; 6] = [Self::Hz1, Self::Hz10, Self::Hz24, Self::Hz30, Self::Hz60, Self::Hz120];

    pub const fn hz(self) -> i32 {
        match self {
            Self::Hz1 => 1,
            Self::Hz10 => 10,
            Self::Hz24 => 24,
            Self::Hz30 => 30,
            Self::Hz60 => 60,
            Self::Hz120 => 120,
        }
    }

    /// The lowest rate of at least `hz`, or the full rate when `hz` exceeds every rate.
    pub fn lowest_at_least_or_full(hz: i32) -> Self {
        Self::ALL
            .into_iter()
            .filter(|rate| rate.hz() >= hz)
            .min_by_key(|rate| rate.hz())
            .unwrap_or(Self::FULL)
    }

    /// Every rate of the panel in Hz, from the lowest to the highest.
    pub fn supported_hz() -> Vec<i32> {
        let mut hz: Vec<i32> = Self::ALL.iter().map(|rate| rate.hz()).collect();
        hz.sort_unstable();
        hz
    }
}

#[cfg(test)]
mod tests {
    use super::RefreshRate;

    #[test]
    fn lowest_at_least_or_full_picks_the_lowest_rate_reaching_the_target() {
        for target in -1..=RefreshRate::FULL.hz() {
            let picked = RefreshRate::lowest_at_least_or_full(target).hz();
            let expected = RefreshRate::supported_hz().into_iter().find(|&hz| hz >= target);
            assert_eq!(Some(picked), expected, "target {target} Hz");
        }
    }

    #[test]
    fn lowest_at_least_or_full_falls_back_to_the_full_rate_above_it() {
        let above = RefreshRate::FULL.hz() + 1;
        assert_eq!(RefreshRate::lowest_at_least_or_full(above), RefreshRate::FULL);
    }

    #[test]
    fn supported_hz_is_strictly_ascending_and_lists_every_rate() {
        let hz = RefreshRate::supported_hz();
        assert!(hz.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(RefreshRate::ALL.iter().all(|rate| hz.contains(&rate.hz())));
    }
}
