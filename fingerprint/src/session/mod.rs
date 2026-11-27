// SPDX-FileCopyrightText: 2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The session loop: one thread that owns the Goodix module and the open session, and handles
//! binder calls, messages from the module, the FOD brightness and the lockout timer in the order
//! they arrive.

mod open_session;
mod operations;
#[cfg(test)]
mod tests;

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::mpsc::SyncSender,
    time::{Duration, Instant},
};

use android_hardware_biometrics_fingerprint::aidl::android::hardware::biometrics::fingerprint::ISessionCallback::ISessionCallback;
use binder::Strong;
use log::{error, info, warn};
use nix::{
    errno::Errno,
    poll::{poll, PollFd, PollFlags, PollTimeout},
};

use self::open_session::OpenSession;
use crate::{
    auth_token::{LegacyAuthToken, MacLengthError},
    device::{ExtCommand, FingerprintDevice},
    event::Enumeration,
    inbox::Inbox,
    vendor::VendorMessage,
};

/// The id of a session, counted from 1 for the life of the process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionId(u64);

/// A session is open while another one is created.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Open session already exists!")]
pub struct SessionAlreadyOpen;

/// An input of the session loop.
pub enum Input {
    /// `createSession`: opens a session for `user_id` and answers through `opened`.
    Open {
        /// The user whose templates the session uses.
        user_id: i32,
        /// The callback the session reports to.
        callback: Strong<dyn ISessionCallback>,
        /// Receives the id of the new session.
        opened: SyncSender<Result<SessionId, SessionAlreadyOpen>>,
    },
    /// A call on the binder object of session `0`.
    Session(SessionId, SessionInput),
    /// A message from the Goodix module.
    Vendor(VendorMessage),
}

/// A call on the binder object of a session.
pub enum SessionInput {
    /// An operation that runs after the operations before it.
    Operation(Operation),
    /// `onPointerDown`: a finger touches the sensor.
    PointerDown,
    /// `onPointerUp`: the finger left the sensor.
    PointerUp,
    /// `onUiReady`: the overlay under the finger is shown.
    UiReady,
    /// `cancel` on the cancellation signal of an operation.
    Cancel,
    /// `close`, or the death of the framework.
    Close,
}

/// An operation of a session.
pub enum Operation {
    /// `generateChallenge`.
    GenerateChallenge,
    /// `revokeChallenge`.
    RevokeChallenge(i64),
    /// `enroll`, with the token translated for the Goodix module.
    Enroll(Result<LegacyAuthToken, MacLengthError>),
    /// `authenticate`.
    Authenticate(i64),
    /// `detectInteraction`.
    DetectInteraction,
    /// `enumerateEnrollments`.
    EnumerateEnrollments,
    /// `removeEnrollments`.
    RemoveEnrollments(Vec<i32>),
    /// `getAuthenticatorId`.
    GetAuthenticatorId,
    /// `invalidateAuthenticatorId`.
    InvalidateAuthenticatorId,
    /// `resetLockout`.
    ResetLockout,
}

/// Work that runs after the work queued before it.
enum Queued {
    Operation(SessionId, Operation),
    WaitForFod(FodWait),
    FingerUp,
    Cancel(SessionId),
}

/// Touch `touch` of session `session` waits for the FOD brightness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FodWait {
    session: SessionId,
    touch: u64,
}

/// How a wait for the FOD brightness ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FodWaitOutcome {
    Lit,
    TouchEnded,
    Unavailable,
}

/// The settings of the session loop.
pub struct LoopConfig {
    /// The sysfs directory with the FOD nodes of the panel.
    pub panel_dir: PathBuf,
    /// How long a timed lockout lasts.
    pub timed_lockout: Duration,
}

/// The loop that owns the Goodix module and the open session.
pub struct SessionLoop<D> {
    device: D,
    inbox: Inbox,
    config: LoopConfig,
    last_session: u64,
    session: Option<OpenSession>,
    enumeration: Enumeration,
    queue: VecDeque<Queued>,
    wait: Option<FodWait>,
}

impl<D: FingerprintDevice> SessionLoop<D> {
    /// A loop that drives `device` and reads its inputs from `inbox`.
    pub fn new(device: D, inbox: Inbox, config: LoopConfig) -> Self {
        Self {
            device,
            inbox,
            config,
            last_session: 0,
            session: None,
            enumeration: Enumeration::default(),
            queue: VecDeque::new(),
            wait: None,
        }
    }

    /// Handles inputs and runs queued work until the process ends.
    pub fn run(mut self) {
        loop {
            self.receive_inputs();
            self.expire_lockout(Instant::now());
            if let Some(wait) = self.wait {
                if let Some(outcome) = self.wait_outcome(wait) {
                    self.wait = None;
                    self.finish_wait(wait, outcome);
                    continue;
                }
            } else if let Some(queued) = self.queue.pop_front() {
                self.run_queued(queued);
                continue;
            }
            self.wait_for_change();
        }
    }

    fn receive_inputs(&mut self) {
        self.inbox.clear_signal();
        while let Some(input) = self.inbox.next_input() {
            self.handle_input(input);
        }
    }

    /// Blocks until an input arrives, the panel changes during a FOD wait, or the lockout timer
    /// ends.
    fn wait_for_change(&self) {
        let fod = self
            .wait
            .and_then(|wait| self.session.as_ref().filter(|session| session.id == wait.session))
            .and_then(|session| session.fod.as_ref().ok());
        let timeout = self.lockout_deadline().map_or(PollTimeout::NONE, |deadline| {
            let left = deadline.saturating_duration_since(Instant::now());
            PollTimeout::try_from(left.as_millis().saturating_add(1)).unwrap_or(PollTimeout::MAX)
        });
        let signal = PollFd::new(self.inbox.signal(), PollFlags::POLLIN);
        let polled = match fod {
            Some(fod) => {
                let changes = PollFd::new(
                    fod.change_notifications(),
                    PollFlags::POLLPRI | PollFlags::POLLERR,
                );
                poll(&mut [signal, changes], timeout)
            }
            None => poll(&mut [signal], timeout),
        };
        match polled {
            Ok(_ready_count) => {}
            Err(Errno::EINTR) => {}
            Err(errno) => error!("Cannot poll the inputs of the session loop: {errno}"),
        }
    }

    fn handle_input(&mut self, input: Input) {
        match input {
            Input::Open { user_id, callback, opened } => {
                let result = self.open(user_id, callback);
                if opened.send(result).is_err() {
                    warn!("createSession returned before its session opened");
                }
            }
            Input::Session(id, input) => self.handle_session_input(id, input),
            Input::Vendor(message) => self.handle_vendor_message(message),
        }
    }

    fn handle_session_input(&mut self, id: SessionId, input: SessionInput) {
        let Some(session) = self.session.as_mut().filter(|session| session.id == id) else {
            warn!("Dropping a call on session {id:?}, which is closed");
            return;
        };
        match input {
            SessionInput::Operation(operation) => {
                self.queue.push_back(Queued::Operation(id, operation));
            }
            SessionInput::PointerDown => {
                info!("onPointerDown");
                let touch = session.touches.begin();
                self.queue.push_back(Queued::WaitForFod(FodWait { session: id, touch }));
            }
            SessionInput::PointerUp => {
                info!("onPointerUp");
                session.end_touch();
                self.queue.push_back(Queued::FingerUp);
            }
            SessionInput::UiReady => {
                info!("onUiReady");
                session.ui_ready();
            }
            SessionInput::Cancel => {
                info!("cancel");
                session.end_touch();
                self.queue.push_back(Queued::Cancel(id));
            }
            SessionInput::Close => {
                info!("close");
                session.end_touch();
                self.queue.push_back(Queued::FingerUp);
                if let Some(closed) = self.session.take() {
                    closed.notify(ISessionCallback::onSessionClosed);
                }
            }
        }
    }

    fn open(
        &mut self,
        user_id: i32,
        callback: Strong<dyn ISessionCallback>,
    ) -> Result<SessionId, SessionAlreadyOpen> {
        if self.session.is_some() {
            return Err(SessionAlreadyOpen);
        }
        self.last_session += 1;
        let id = SessionId(self.last_session);
        let session = OpenSession::new(id, user_id, callback, &self.inbox.sender(), &self.config);
        if let Err(error) = self.device.set_active_group(session.group(), &session.store_path()) {
            error!("{error}");
        }
        self.session = Some(session);
        Ok(id)
    }

    fn send_finger_command(&mut self, command: ExtCommand) {
        if let Err(error) = self.device.send_ext_command(command) {
            error!("{error}");
        }
    }

    /// Ends the touch of the open session and tells the sensor that the finger is up.
    fn end_operation(&mut self) {
        if let Some(session) = &mut self.session {
            session.end_touch();
        }
        self.send_finger_command(ExtCommand::FingerUp);
    }

    fn lockout_deadline(&self) -> Option<Instant> {
        self.session.as_ref().and_then(OpenSession::lockout_deadline)
    }
}
