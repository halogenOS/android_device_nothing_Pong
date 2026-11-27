// SPDX-FileCopyrightText: 2025 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The bursts of fast performs, such as fast typing or a swipe over an alphabet scroller.

use std::time::{Duration, Instant};

/// Two performs closer than this belong to one burst, so the window covers both the pauses of
/// two-finger typing and fast swipes. The value is the haptic feel tuned in the earlier C++ HAL
/// (commit 34814851), not a derived one.
const WINDOW: Duration = Duration::from_millis(100);

/// The performs at the start of a burst that play after the queued patterns, so every key of
/// fast typing gives feedback. Later performs discard the queue first, so a swipe does not queue
/// patterns past its animation. The value is the haptic feel tuned in the earlier C++ HAL (commit
/// 34814851), not a derived one.
const QUEUED_PERFORMS: u32 = 3;

/// What happens to the queued patterns before a perform plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuedPatterns {
    Keep,
    Discard,
}

/// The burst the last perform belongs to.
#[derive(Debug, Default)]
pub struct BurstTracker {
    last_perform: Option<Instant>,
    performs_in_burst: u32,
}

impl BurstTracker {
    /// Records a perform at `now` and decides what happens to the queued patterns.
    pub fn record_perform(&mut self, now: Instant) -> QueuedPatterns {
        let in_burst =
            self.last_perform.replace(now).is_some_and(|last| now.duration_since(last) < WINDOW);
        self.performs_in_burst =
            if in_burst { self.performs_in_burst.saturating_add(1) } else { 1 };
        if self.performs_in_burst > QUEUED_PERFORMS {
            QueuedPatterns::Discard
        } else {
            QueuedPatterns::Keep
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record_at(offsets_ms: &[u64]) -> Vec<QueuedPatterns> {
        let start = Instant::now();
        let mut tracker = BurstTracker::default();
        offsets_ms
            .iter()
            .map(|&offset| tracker.record_perform(start + Duration::from_millis(offset)))
            .collect()
    }

    #[test]
    fn discards_the_queue_from_the_fourth_perform_of_a_burst() {
        use QueuedPatterns::{Discard, Keep};
        assert_eq!(
            record_at(&[0, 60, 120, 180, 240, 300]),
            [Keep, Keep, Keep, Discard, Discard, Discard]
        );
    }

    #[test]
    fn starts_a_new_burst_after_a_pause_of_the_window() {
        use QueuedPatterns::{Discard, Keep};
        assert_eq!(
            record_at(&[0, 60, 120, 180, 280, 340, 400, 460]),
            [Keep, Keep, Keep, Discard, Keep, Keep, Keep, Discard]
        );
    }

    #[test]
    fn keeps_the_queue_for_performs_slower_than_the_window() {
        assert_eq!(record_at(&[0, 100, 200, 300, 400]), [QueuedPatterns::Keep; 5]);
    }
}
