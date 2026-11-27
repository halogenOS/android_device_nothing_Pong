// SPDX-FileCopyrightText: 2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! What the session loop does for queued work, a finished FOD wait, a message from the Goodix
//! module and the lockout.

use std::time::Instant;

use android_hardware_biometrics_fingerprint::aidl::android::hardware::biometrics::fingerprint::{
    Error::Error, ISessionCallback::ISessionCallback,
};
use log::{debug, error, info, warn};

use super::{
    open_session::LockoutTimer, FodWait, FodWaitOutcome, Operation, Queued, SessionId, SessionLoop,
};
use crate::{
    device::{DeviceError, ExtCommand, FingerprintDevice},
    event::{FrameworkAcquired, FrameworkError, Reaction},
    lockout::{FailedAttempts, Lockout},
    vendor::{VendorAcquired, VendorError, VendorMessage},
};

/// How long an enrollment waits for samples, in seconds.
const ENROLL_TIMEOUT_SECS: u32 = 60;

impl<D: FingerprintDevice> SessionLoop<D> {
    pub(super) fn run_queued(&mut self, queued: Queued) {
        match queued {
            Queued::Operation(id, operation) => {
                if self.session.as_ref().is_some_and(|session| session.id == id) {
                    self.run_operation(operation);
                } else {
                    warn!("Dropping an operation of session {id:?}, which is closed");
                }
            }
            Queued::WaitForFod(wait) => self.wait = Some(wait),
            Queued::FingerUp => self.send_finger_command(ExtCommand::FingerUp),
            Queued::Cancel(id) => self.cancel(id),
        }
    }

    /// The outcome of `wait`, or `None` while it still waits.
    pub(super) fn wait_outcome(&self, wait: FodWait) -> Option<FodWaitOutcome> {
        let Some(session) = self.session.as_ref().filter(|session| session.id == wait.session)
        else {
            return Some(FodWaitOutcome::TouchEnded);
        };
        if session.touches.active != Some(wait.touch) {
            return Some(FodWaitOutcome::TouchEnded);
        }
        let Ok(fod) = &session.fod else { return Some(FodWaitOutcome::Unavailable) };
        match fod.is_lit() {
            Ok(true) if session.touches.overlay_ready == Some(wait.touch) => {
                Some(FodWaitOutcome::Lit)
            }
            Ok(_) => None,
            Err(error) => {
                error!("failed to read fod_ui: {error}");
                Some(FodWaitOutcome::Unavailable)
            }
        }
    }

    pub(super) fn finish_wait(&mut self, wait: FodWait, outcome: FodWaitOutcome) {
        debug!("FOD wait of touch {} ended: {outcome:?}", wait.touch);
        match outcome {
            FodWaitOutcome::Lit => {
                self.send_finger_command(ExtCommand::FingerDown);
                self.check_sensor_lockout();
            }
            FodWaitOutcome::TouchEnded => {}
            FodWaitOutcome::Unavailable => {
                self.end_operation();
                self.notify(|callback| callback.onError(Error::UNABLE_TO_PROCESS, 0));
            }
        }
    }

    /// Ends a timed lockout whose time passed, clearing it unless a reset or a permanent
    /// lockout came first.
    pub(super) fn expire_lockout(&mut self, now: Instant) {
        let Some(session) = &mut self.session else { return };
        let Some(timer) = session.lockout_timer.filter(|timer| timer.deadline <= now) else {
            return;
        };
        session.lockout_timer = None;
        if timer.clears_lockout {
            session.lockout.reset(FailedAttempts::Keep);
            session.notify(ISessionCallback::onLockoutCleared);
        }
    }

    pub(super) fn handle_vendor_message(&mut self, message: VendorMessage) {
        if self.session.is_none() {
            error!("A message from the Goodix module arrived before a session was opened.");
            return;
        }
        match message {
            VendorMessage::Error(VendorError::Unknown(code)) => {
                error!("Unknown error from fingerprint vendor library: {code}");
            }
            VendorMessage::Acquired(VendorAcquired::Unknown(code)) => {
                error!("Unknown acquiredmsg from fingerprint vendor library: {code}");
            }
            _ => debug!("{message:?}"),
        }
        if let Some(reaction) = message.reaction(&mut self.enumeration) {
            self.react(reaction);
        }
    }

    fn react(&mut self, reaction: Reaction) {
        match reaction {
            Reaction::Error(FrameworkError { error, vendor_code }) => {
                self.end_operation();
                self.notify(|callback| callback.onError(error, vendor_code));
            }
            Reaction::Acquired(FrameworkAcquired { info, vendor_code }) => {
                self.notify(|callback| callback.onAcquired(info, vendor_code));
            }
            Reaction::VendorAcquired { vendor_code } => {
                warn!("onAcquired(AcquiredInfo::VENDOR, {vendor_code})");
            }
            Reaction::EnrollmentProgress { enrollment_id, remaining } => {
                if remaining == 0 {
                    self.end_operation();
                }
                self.notify(|callback| callback.onEnrollmentProgress(enrollment_id, remaining));
            }
            Reaction::EnrollmentsRemoved(enrollment_ids) => {
                self.notify(|callback| callback.onEnrollmentsRemoved(&enrollment_ids));
            }
            Reaction::AuthenticationSucceeded { enrollment_id, token } => {
                self.notify(|callback| callback.onAuthenticationSucceeded(enrollment_id, &token));
                if let Some(session) = &mut self.session {
                    session.lockout.reset(FailedAttempts::Forget);
                }
                self.end_operation();
            }
            Reaction::AuthenticationFailed => {
                self.notify(ISessionCallback::onAuthenticationFailed);
                if let Some(session) = &mut self.session {
                    session.lockout.add_failed_attempt(Instant::now());
                }
                self.check_sensor_lockout();
            }
            Reaction::EnrollmentsEnumerated(enrollment_ids) => {
                self.notify(|callback| callback.onEnrollmentsEnumerated(&enrollment_ids));
            }
        }
    }

    fn check_sensor_lockout(&mut self) {
        let now = Instant::now();
        let Some(lockout) = self.session.as_mut().map(|session| session.lockout.lockout(now))
        else {
            return;
        };
        if lockout != Lockout::None {
            self.end_operation();
        }
        let Some(session) = &mut self.session else { return };
        match lockout {
            Lockout::None => {}
            Lockout::Permanent => {
                error!("Fail: lockout permanent");
                session.notify(ISessionCallback::onLockoutPermanent);
                if let Some(timer) = &mut session.lockout_timer {
                    timer.clears_lockout = false;
                }
            }
            Lockout::Timed { time_left } => {
                let time_left_ms = i64::try_from(time_left.as_millis()).unwrap_or(i64::MAX);
                error!("Fail: lockout timed: {time_left_ms}");
                session.notify(|callback| callback.onLockoutTimed(time_left_ms));
                if session.lockout_timer.is_none() {
                    session.lockout_timer =
                        Some(LockoutTimer { deadline: now + time_left, clears_lockout: true });
                }
            }
        }
    }

    fn cancel(&mut self, id: SessionId) {
        self.send_finger_command(ExtCommand::FingerUp);
        let cancelled = self.device.cancel();
        self.receive_inputs();
        match cancelled {
            Ok(()) if self.session.as_ref().is_some_and(|session| session.id == id) => {
                self.notify(|callback| callback.onError(Error::CANCELED, 0));
            }
            Ok(()) => {}
            Err(error) => error!("{error}"),
        }
    }

    fn run_operation(&mut self, operation: Operation) {
        let Some(group) = self.session.as_ref().map(super::open_session::OpenSession::group) else {
            return;
        };
        match operation {
            Operation::GenerateChallenge => {
                let challenge = self.device.pre_enroll();
                info!("generateChallenge: {challenge}");
                self.notify(|callback| callback.onChallengeGenerated(challenge.cast_signed()));
            }
            Operation::RevokeChallenge(challenge) => {
                info!("revokeChallenge: {challenge}");
                self.end_operation();
                if let Err(error) = self.device.post_enroll() {
                    warn!("{error}");
                }
                self.notify(|callback| callback.onChallengeRevoked(challenge));
            }
            Operation::Enroll(token) => {
                info!("enroll");
                match token {
                    Ok(token) => {
                        let started = self.device.enroll(&token, group, ENROLL_TIMEOUT_SECS);
                        self.report_failed_start(started);
                    }
                    Err(error) => {
                        error!("{error}");
                        self.notify(|callback| callback.onError(Error::UNABLE_TO_PROCESS, 0));
                    }
                }
            }
            Operation::Authenticate(operation_id) => {
                info!("authenticate");
                let started = self.device.authenticate(operation_id.cast_unsigned(), group);
                self.report_failed_start(started);
            }
            Operation::DetectInteraction => {
                info!("detectInteraction is not supported");
                self.notify(|callback| callback.onError(Error::UNABLE_TO_PROCESS, 0));
            }
            Operation::EnumerateEnrollments => {
                info!("enumerateEnrollments");
                if let Err(error) = self.device.enumerate() {
                    error!("{error}");
                }
            }
            Operation::RemoveEnrollments(enrollment_ids) => {
                info!("removeEnrollments, size: {}", enrollment_ids.len());
                for enrollment_id in enrollment_ids {
                    if let Err(error) = self.device.remove(group, enrollment_id.cast_unsigned()) {
                        error!("{error}");
                    }
                }
            }
            Operation::GetAuthenticatorId => {
                let authenticator_id = self.device.authenticator_id();
                info!("getAuthenticatorId: {authenticator_id}");
                self.notify(|callback| {
                    callback.onAuthenticatorIdRetrieved(authenticator_id.cast_signed())
                });
                self.send_finger_command(ExtCommand::FingerUp);
            }
            Operation::InvalidateAuthenticatorId => {
                let authenticator_id = self.device.authenticator_id();
                info!("invalidateAuthenticatorId: {authenticator_id}");
                self.notify(|callback| {
                    callback.onAuthenticatorIdInvalidated(authenticator_id.cast_signed())
                });
            }
            Operation::ResetLockout => {
                info!("resetLockout");
                let Some(session) = &mut self.session else { return };
                session.lockout.reset(FailedAttempts::Forget);
                session.notify(ISessionCallback::onLockoutCleared);
                if let Some(timer) = &mut session.lockout_timer {
                    timer.clears_lockout = false;
                }
            }
        }
    }

    /// Tells the framework that an enrollment or authentication could not start.
    fn report_failed_start(&self, started: Result<(), DeviceError>) {
        if let Err(error) = started {
            error!("{error}");
            self.notify(|callback| callback.onError(Error::UNABLE_TO_PROCESS, error.status.get()));
        }
    }

    fn notify(&self, call: impl FnOnce(&dyn ISessionCallback) -> binder::Result<()>) {
        if let Some(session) = &self.session {
            session.notify(call);
        }
    }
}
