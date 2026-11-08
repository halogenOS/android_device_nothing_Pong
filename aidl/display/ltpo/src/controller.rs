// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! Chooses the refresh rate of the panel for the targets set by the system.

use std::{
    io,
    time::{Duration, Instant},
};

use log::error;

use crate::{rate_mode::RateMode, refresh_rate::RefreshRate};

/// A full-rate target sets the full rate for this long, so a lower target right after a touch
/// does not make the animation started by the touch stutter.
const TOUCH_BOOST_HOLD: Duration = Duration::from_millis(200);

/// The panel, which runs at the rate selected last.
pub trait Panel {
    fn select(&self, rate: RefreshRate) -> io::Result<()>;
}

/// The rate of the panel, and the state that sets it.
pub struct Controller<P> {
    /// `None` when the panel driver cannot be opened. Every target then gets the full rate.
    panel: Option<P>,
    enabled: bool,
    /// The rate written last.
    current: RefreshRate,
    boost_until: Option<Instant>,
}

impl<P: Panel> Controller<P> {
    /// Starts enabled at the full rate. The full rate is written, because a HAL stopped by init
    /// can leave the panel at a lower one.
    pub fn new(panel: Option<P>) -> Self {
        let mut controller =
            Self { panel, enabled: true, current: RefreshRate::FULL, boost_until: None };
        controller.select(RefreshRate::FULL);
        controller
    }

    pub fn current(&self) -> RefreshRate {
        self.current
    }

    /// Turns the control on or off. Off returns the panel to the full rate.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.select(RefreshRate::FULL);
        }
    }

    /// Moves the panel toward `target_hz` within the mode returned by `mode`, which is read only
    /// while the control is on. Returns the rate the panel runs at afterwards.
    pub fn set_target(
        &mut self,
        target_hz: i32,
        mode: impl FnOnce() -> RateMode,
        now: Instant,
    ) -> RefreshRate {
        if !self.enabled || self.panel.is_none() {
            return RefreshRate::FULL;
        }
        let hz = self.hold_touch_boost(mode().allowed_hz(target_hz), now);
        let rate = RefreshRate::lowest_at_least_or_full(hz);
        if rate != self.current {
            self.select(rate);
        }
        self.current
    }

    /// A full-rate target starts a boost. While it lasts, the full rate replaces lower ones.
    fn hold_touch_boost(&mut self, hz: i32, now: Instant) -> i32 {
        if hz >= RefreshRate::FULL.hz() {
            self.boost_until = Some(now + TOUCH_BOOST_HOLD);
            hz
        } else if self.boost_until.is_some_and(|until| now < until) {
            RefreshRate::FULL.hz()
        } else {
            hz
        }
    }

    fn select(&mut self, rate: RefreshRate) {
        let Some(panel) = &self.panel else { return };
        match panel.select(rate) {
            Ok(()) => self.current = rate,
            Err(error) => error!("Cannot set the panel to {} Hz: {error}", rate.hz()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        io,
        time::{Duration, Instant},
    };

    use super::{Controller, Panel, TOUCH_BOOST_HOLD};
    use crate::{rate_mode::RateMode, refresh_rate::RefreshRate};

    /// Records every rate selected, and fails each selection while `failing` is true.
    #[derive(Default)]
    struct RecordingPanel {
        selected: RefCell<Vec<i32>>,
        failing: bool,
    }

    impl Panel for &RecordingPanel {
        fn select(&self, rate: RefreshRate) -> io::Result<()> {
            self.selected.borrow_mut().push(rate.hz());
            if self.failing {
                Err(io::ErrorKind::InvalidInput.into())
            } else {
                Ok(())
            }
        }
    }

    impl RecordingPanel {
        /// The rates selected after the full rate written at start.
        fn selected_after_start(&self) -> Vec<i32> {
            self.selected.borrow()[1..].to_vec()
        }
    }

    const VRR: fn() -> RateMode = || RateMode::Vrr;

    fn after_boost(start: Instant) -> Instant {
        start + TOUCH_BOOST_HOLD + Duration::from_millis(1)
    }

    #[test]
    fn start_writes_the_full_rate() {
        let panel = RecordingPanel::default();
        let _controller = Controller::new(Some(&panel));
        assert_eq!(*panel.selected.borrow(), [RefreshRate::FULL.hz()]);
    }

    #[test]
    fn writes_only_a_changed_rate() {
        let panel = RecordingPanel::default();
        let mut controller = Controller::new(Some(&panel));
        let now = Instant::now();
        let chosen = [60, 60, 24].map(|hz| controller.set_target(hz, VRR, now).hz());
        assert_eq!(chosen, [60, 60, 24]);
        assert_eq!(panel.selected_after_start(), [60, 24]);
    }

    #[test]
    fn full_rate_target_holds_off_lower_targets_until_the_boost_ends() {
        let panel = RecordingPanel::default();
        let mut controller = Controller::new(Some(&panel));
        let start = Instant::now();
        assert_eq!(controller.set_target(120, VRR, start), RefreshRate::FULL);
        assert_eq!(controller.set_target(1, VRR, start + TOUCH_BOOST_HOLD / 2), RefreshRate::FULL);
        assert_eq!(controller.set_target(1, VRR, after_boost(start)), RefreshRate::IDLE);
        assert_eq!(panel.selected_after_start(), [1]);
    }

    #[test]
    fn idle_mode_rounds_a_middle_target_up_to_full() {
        let panel = RecordingPanel::default();
        let mut controller = Controller::new(Some(&panel));
        assert_eq!(controller.set_target(30, || RateMode::Idle, Instant::now()), RefreshRate::FULL);
        assert!(panel.selected_after_start().is_empty());
    }

    #[test]
    fn disabling_writes_full_and_later_targets_get_full_without_reading_the_mode() {
        let panel = RecordingPanel::default();
        let mut controller = Controller::new(Some(&panel));
        let start = Instant::now();
        let _idle = controller.set_target(1, VRR, start);
        controller.set_enabled(false);
        let unread = || -> RateMode { panic!("the mode is read while the control is off") };
        assert_eq!(controller.set_target(1, unread, after_boost(start)), RefreshRate::FULL);
        assert_eq!(panel.selected_after_start(), [1, 120]);
    }

    #[test]
    fn a_failed_write_returns_the_rate_the_panel_still_runs_at() {
        let panel = RecordingPanel { failing: true, ..RecordingPanel::default() };
        let mut controller = Controller::new(Some(&panel));
        assert_eq!(controller.set_target(1, VRR, Instant::now()), RefreshRate::FULL);
        assert_eq!(controller.current(), RefreshRate::FULL);
    }

    #[test]
    fn without_a_panel_every_target_gets_full_also_when_enabled() {
        let mut controller = Controller::<&RecordingPanel>::new(None);
        controller.set_enabled(true);
        assert_eq!(controller.set_target(1, VRR, Instant::now()), RefreshRate::FULL);
    }
}
