// SPDX-FileCopyrightText: 2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The lockout after failed authentication attempts.

use std::time::{Duration, Instant};

/// Failed attempts that lock authentication out for the timed lockout.
const TIMED_THRESHOLD: u32 = 5;
/// Failed attempts that lock authentication out until the lockout is reset.
const PERMANENT_THRESHOLD: u32 = 20;
/// How long a timed lockout lasts.
pub const TIMED_LOCKOUT: Duration = Duration::from_secs(30);

/// The failed attempts and the lockout they caused.
#[derive(Debug)]
pub struct LockoutTracker {
    timed_lockout: Duration,
    failed_attempts: u32,
    mode: Mode,
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    None,
    Timed { since: Instant },
    Permanent,
}

/// The lockout at a moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lockout {
    /// Authentication is allowed.
    None,
    /// Authentication is locked out for `time_left`.
    Timed {
        /// The time until the lockout ends.
        time_left: Duration,
    },
    /// Authentication is locked out until the lockout is reset.
    Permanent,
}

/// Whether a reset that clears the lockout also forgets the failed attempts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailedAttempts {
    /// The failed attempts start again from 0.
    Forget,
    /// The next failed attempt locks authentication out again.
    Keep,
}

impl LockoutTracker {
    /// A tracker whose timed lockout lasts `timed_lockout`.
    pub fn new(timed_lockout: Duration) -> Self {
        Self { timed_lockout, failed_attempts: 0, mode: Mode::None }
    }

    /// Clears the lockout.
    pub fn reset(&mut self, failed_attempts: FailedAttempts) {
        if failed_attempts == FailedAttempts::Forget {
            self.failed_attempts = 0;
        }
        self.mode = Mode::None;
    }

    /// Counts a failed attempt at `now`.
    pub fn add_failed_attempt(&mut self, now: Instant) {
        self.failed_attempts = self.failed_attempts.saturating_add(1);
        if self.failed_attempts >= PERMANENT_THRESHOLD {
            self.mode = Mode::Permanent;
        } else if self.failed_attempts >= TIMED_THRESHOLD {
            self.mode = Mode::Timed { since: now };
        }
    }

    /// The lockout at `now`. A timed lockout ends once more than its duration has passed.
    pub fn lockout(&mut self, now: Instant) -> Lockout {
        match self.mode {
            Mode::None => Lockout::None,
            Mode::Permanent => Lockout::Permanent,
            Mode::Timed { since } => {
                if let Some(time_left) = self.timed_lockout.checked_sub(now - since) {
                    Lockout::Timed { time_left }
                } else {
                    self.mode = Mode::None;
                    Lockout::None
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracker_after_failures(failures: u32, now: Instant) -> LockoutTracker {
        let mut tracker = LockoutTracker::new(TIMED_LOCKOUT);
        (0..failures).for_each(|_| tracker.add_failed_attempt(now));
        tracker
    }

    #[test]
    fn locks_out_for_the_timed_lockout_after_five_failures() {
        let now = Instant::now();
        assert_eq!(tracker_after_failures(4, now).lockout(now), Lockout::None);
        let mut tracker = tracker_after_failures(5, now);
        assert_eq!(tracker.lockout(now), Lockout::Timed { time_left: TIMED_LOCKOUT });
        let later = now + Duration::from_millis(1_500);
        assert_eq!(
            tracker.lockout(later),
            Lockout::Timed { time_left: TIMED_LOCKOUT - Duration::from_millis(1_500) }
        );
    }

    #[test]
    fn ends_the_timed_lockout_once_more_than_its_duration_passed() {
        let now = Instant::now();
        let mut tracker = tracker_after_failures(5, now);
        assert_eq!(
            tracker.lockout(now + TIMED_LOCKOUT),
            Lockout::Timed { time_left: Duration::ZERO }
        );
        assert_eq!(tracker.lockout(now + TIMED_LOCKOUT + Duration::from_millis(1)), Lockout::None);
        assert_eq!(tracker.lockout(now), Lockout::None);
    }

    #[test]
    fn restarts_the_timed_lockout_with_every_further_failure() {
        let now = Instant::now();
        let mut tracker = tracker_after_failures(5, now);
        let later = now + Duration::from_secs(20);
        tracker.add_failed_attempt(later);
        assert_eq!(tracker.lockout(later), Lockout::Timed { time_left: TIMED_LOCKOUT });
    }

    #[test]
    fn locks_out_permanently_after_twenty_failures() {
        let now = Instant::now();
        assert!(matches!(tracker_after_failures(19, now).lockout(now), Lockout::Timed { .. }));
        let mut tracker = tracker_after_failures(20, now);
        assert_eq!(tracker.lockout(now + Duration::from_secs(3600)), Lockout::Permanent);
    }

    #[test]
    fn locks_out_again_on_the_next_failure_after_a_reset_that_keeps_the_attempts() {
        let now = Instant::now();
        let mut tracker = tracker_after_failures(5, now);
        tracker.reset(FailedAttempts::Keep);
        assert_eq!(tracker.lockout(now), Lockout::None);
        tracker.add_failed_attempt(now);
        assert_eq!(tracker.lockout(now), Lockout::Timed { time_left: TIMED_LOCKOUT });
    }

    #[test]
    fn needs_five_failures_again_after_a_reset_that_forgets_them() {
        let now = Instant::now();
        let mut tracker = tracker_after_failures(19, now);
        tracker.reset(FailedAttempts::Forget);
        tracker.add_failed_attempt(now);
        assert_eq!(tracker.lockout(now), Lockout::None);
    }
}
