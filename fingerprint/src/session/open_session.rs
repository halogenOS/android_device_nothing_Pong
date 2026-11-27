// SPDX-FileCopyrightText: 2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The state of the open session: its callback, the touches on the sensor, the FOD nodes and the
//! lockout.

use std::{ffi::CString, time::Instant};

use android_hardware_biometrics_fingerprint::aidl::android::hardware::biometrics::fingerprint::ISessionCallback::ISessionCallback;
use binder::{DeathRecipient, IBinder, Strong};
use log::{error, info, warn};

use super::{Input, LoopConfig, SessionId, SessionInput};
use crate::{
    fod::{FodIllumination, FodOpenError},
    inbox::InboxSender,
    lockout::LockoutTracker,
};

/// The session that the framework opened for a user.
pub struct OpenSession {
    pub id: SessionId,
    user_id: i32,
    callback: Strong<dyn ISessionCallback>,
    pub fod: Result<FodIllumination, FodOpenError>,
    pub touches: Touches,
    pub lockout: LockoutTracker,
    pub lockout_timer: Option<LockoutTimer>,
    _death_recipient: Option<DeathRecipient>,
}

/// The touches on the sensor, numbered from 1.
#[derive(Debug, Default)]
pub struct Touches {
    last: u64,
    /// The touch whose finger is on the sensor.
    pub active: Option<u64>,
    /// The touch for which the overlay under the finger is shown.
    pub overlay_ready: Option<u64>,
}

/// The end of a timed lockout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockoutTimer {
    /// When the lockout ends.
    pub deadline: Instant,
    /// Whether the end clears the lockout. A reset or a permanent lockout before the end turns
    /// this off.
    pub clears_lockout: bool,
}

impl OpenSession {
    pub fn new(
        id: SessionId,
        user_id: i32,
        callback: Strong<dyn ISessionCallback>,
        inbox: &InboxSender,
        config: &LoopConfig,
    ) -> Self {
        let fod = FodIllumination::open_in(&config.panel_dir);
        if let Err(error) = &fod {
            error!("{error}");
        }
        let death_recipient = link_to_death(&callback, id, inbox.clone());
        Self {
            id,
            user_id,
            callback,
            fod,
            touches: Touches::default(),
            lockout: LockoutTracker::new(config.timed_lockout),
            lockout_timer: None,
            _death_recipient: death_recipient,
        }
    }

    /// The template group of the user, which the Goodix module reads as unsigned.
    pub fn group(&self) -> u32 {
        self.user_id.cast_unsigned()
    }

    /// The directory where the Goodix module stores the templates of the user.
    pub fn store_path(&self) -> CString {
        CString::new(format!("/data/vendor_de/{}/fpdata/", self.user_id))
            .expect("a formatted user id does not contain a NUL")
    }

    /// Calls the framework through the callback of the session.
    pub fn notify(&self, call: impl FnOnce(&dyn ISessionCallback) -> binder::Result<()>) {
        if let Err(status) = call(&*self.callback) {
            warn!("Cannot call the session callback: {status}");
        }
    }

    /// The overlay under the finger is shown, so the panel can show the FOD brightness for the
    /// active touch.
    pub fn ui_ready(&mut self) {
        if self.touches.active.is_some() {
            self.request_fod(true);
        }
        self.touches.overlay_ready = self.touches.active;
    }

    /// Ends the active touch and turns the FOD brightness off.
    pub fn end_touch(&mut self) {
        self.touches.active = None;
        self.request_fod(false);
    }

    pub fn lockout_deadline(&self) -> Option<Instant> {
        self.lockout_timer.map(|timer| timer.deadline)
    }

    fn request_fod(&self, on: bool) {
        if let Ok(fod) = &self.fod {
            if let Err(error) = fod.request(on) {
                error!("failed to write force_fod_ui: {error}");
            }
        }
    }
}

impl Touches {
    /// Starts the next touch and returns its number.
    pub fn begin(&mut self) -> u64 {
        self.last += 1;
        self.active = Some(self.last);
        self.last
    }
}

/// Closes session `id` when the process of `callback` dies.
fn link_to_death(
    callback: &Strong<dyn ISessionCallback>,
    id: SessionId,
    inbox: InboxSender,
) -> Option<DeathRecipient> {
    let mut recipient = DeathRecipient::new(move || {
        info!("FingerprintService has died");
        if let Err(error) = inbox.send(Input::Session(id, SessionInput::Close)) {
            error!("Cannot close the session of the dead FingerprintService: {error}");
        }
    });
    match callback.as_binder().link_to_death(&mut recipient) {
        Ok(()) => Some(recipient),
        Err(status) => {
            warn!("Cannot link to the death of FingerprintService: {status}");
            None
        }
    }
}
