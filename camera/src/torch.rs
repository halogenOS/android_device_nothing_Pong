// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! Which logical cameras get their torch back once the HAL frees the physical cameras behind them.

use std::collections::{BTreeMap, HashMap};

/// A torch status as the camera HAL reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TorchStatus {
    NotAvailable,
    AvailableOff,
    AvailableOn,
}

/// The logical cameras of the HAL, each with the physical cameras it is made of.
#[derive(Debug, Default)]
pub struct LogicalCameras(BTreeMap<String, Vec<String>>);

impl LogicalCameras {
    pub fn insert(&mut self, logical: String, physical: Vec<String>) {
        let _ = self.0.insert(logical, physical);
    }

    /// The logical cameras that contain this camera, each with all of its physical cameras.
    fn containing<'a>(&'a self, camera: &'a str) -> impl Iterator<Item = (&'a String, &'a Vec<String>)> {
        self.0.iter().filter(move |(_, physical)| physical.iter().any(|p| p == camera))
    }
}

/// The torch status last reported for each camera.
#[derive(Debug, Default)]
pub struct TorchTracker {
    reported: HashMap<String, TorchStatus>,
}

impl TorchTracker {
    /// Records a status reported by the HAL. Returns the status to report for each logical camera
    /// whose torch is available again: not open, last reported as not available, and made only of
    /// physical cameras reported as available. The returned statuses count as reported.
    pub fn report(
        &mut self,
        camera: &str,
        status: TorchStatus,
        logical: &LogicalCameras,
        is_open: impl Fn(&str) -> bool,
    ) -> Vec<(String, TorchStatus)> {
        let _ = self.reported.insert(camera.to_owned(), status);
        let freed: Vec<(String, TorchStatus)> = logical
            .containing(camera)
            .filter(|(id, physical)| {
                !is_open(id)
                    && self.reported.get(*id) == Some(&TorchStatus::NotAvailable)
                    && physical.iter().all(|p| self.reported.get(p) == Some(&TorchStatus::AvailableOff))
            })
            .map(|(id, _)| (id.clone(), TorchStatus::AvailableOff))
            .collect();
        for (id, status) in &freed {
            let _ = self.reported.insert(id.clone(), *status);
        }
        freed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TorchStatus::{AvailableOff, AvailableOn, NotAvailable};

    /// Cameras 3 and 4 are made of the physical cameras 0 and 2, as on Pong.
    fn pong() -> LogicalCameras {
        let mut logical = LogicalCameras::default();
        logical.insert("3".into(), vec!["0".into(), "2".into()]);
        logical.insert("4".into(), vec!["0".into(), "2".into()]);
        logical
    }

    /// The HAL reports every back camera as not available while one is open.
    fn open(tracker: &mut TorchTracker, camera: &str, logical: &LogicalCameras) {
        for id in ["0", "2", "3", "4"] {
            assert!(tracker.report(id, NotAvailable, logical, |open| open == camera).is_empty());
        }
    }

    fn none_open(_: &str) -> bool {
        false
    }

    fn freed(ids: &[&str]) -> Vec<(String, TorchStatus)> {
        ids.iter().map(|id| ((*id).to_owned(), AvailableOff)).collect()
    }

    /// The HAL reports the torch statuses while the camera closes, so the camera still counts as open.
    #[test]
    fn closing_a_physical_camera_frees_the_logical_cameras_once_all_their_cameras_are_free() {
        let logical = pong();
        let mut tracker = TorchTracker::default();
        open(&mut tracker, "2", &logical);
        let two_open = |id: &str| id == "2";
        assert!(tracker.report("0", AvailableOff, &logical, two_open).is_empty());
        assert_eq!(tracker.report("2", AvailableOff, &logical, two_open), freed(&["3", "4"]));
    }

    #[test]
    fn an_open_logical_camera_stays_unavailable() {
        let logical = pong();
        let mut tracker = TorchTracker::default();
        open(&mut tracker, "3", &logical);
        let three_open = |id: &str| id == "3";
        assert!(tracker.report("0", AvailableOff, &logical, three_open).is_empty());
        assert_eq!(tracker.report("2", AvailableOff, &logical, three_open), freed(&["4"]));
    }

    #[test]
    fn a_logical_camera_is_freed_only_once() {
        let logical = pong();
        let mut tracker = TorchTracker::default();
        open(&mut tracker, "0", &logical);
        assert!(tracker.report("0", AvailableOff, &logical, none_open).is_empty());
        assert_eq!(tracker.report("2", AvailableOff, &logical, none_open), freed(&["3", "4"]));
        assert!(tracker.report("2", AvailableOff, &logical, none_open).is_empty());
    }

    #[test]
    fn a_physical_torch_that_is_on_keeps_the_logical_cameras_unavailable() {
        let logical = pong();
        let mut tracker = TorchTracker::default();
        open(&mut tracker, "2", &logical);
        assert!(tracker.report("0", AvailableOn, &logical, none_open).is_empty());
        assert!(tracker.report("2", AvailableOff, &logical, none_open).is_empty());
    }

    #[test]
    fn a_camera_outside_every_logical_camera_frees_nothing() {
        let logical = pong();
        let mut tracker = TorchTracker::default();
        open(&mut tracker, "2", &logical);
        assert!(tracker.report("0", AvailableOff, &logical, none_open).is_empty());
        assert!(tracker.report("1", AvailableOff, &logical, none_open).is_empty());
    }
}
