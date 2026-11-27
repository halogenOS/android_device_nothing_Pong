// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

use std::{
    ffi::CStr,
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use android_hardware_biometrics_fingerprint::aidl::android::hardware::biometrics::fingerprint::{
    AcquiredInfo::AcquiredInfo,
    Error::Error,
    ISessionCallback::{BnSessionCallback, ISessionCallback},
};
use android_hardware_keymaster::aidl::android::hardware::keymaster::HardwareAuthToken::HardwareAuthToken;
use binder::{BinderFeatures, Interface, Strong};

use super::{Input, LoopConfig, Operation, SessionId, SessionInput, SessionLoop};
use crate::{
    auth_token::LegacyAuthToken,
    device::{DeviceResult, ExtCommand, FingerprintDevice},
    fod::tests::Panel,
    inbox::{Inbox, InboxSender, VendorMessageSender},
    lockout::TIMED_LOCKOUT,
    vendor::{Finger, VendorAcquired, VendorError, VendorMessage},
};

/// A call that the session loop made on the fake Goodix module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeviceCall {
    SetActiveGroup(u32),
    Command(ExtCommand),
    Cancel,
    AuthenticatorId,
    Other,
}

/// A Goodix module that records its calls and, if set, sends a message from inside `cancel`.
struct FakeDevice {
    calls: Arc<Mutex<Vec<DeviceCall>>>,
    message_during_cancel: Option<(VendorMessageSender, VendorMessage)>,
}

impl FakeDevice {
    fn record(&self, call: DeviceCall) {
        self.calls.lock().expect("a test thread panicked").push(call);
    }
}

impl FingerprintDevice for FakeDevice {
    fn set_active_group(&mut self, group: u32, _store_path: &CStr) -> DeviceResult {
        self.record(DeviceCall::SetActiveGroup(group));
        Ok(())
    }

    fn pre_enroll(&mut self) -> u64 {
        self.record(DeviceCall::Other);
        1
    }

    fn enroll(
        &mut self,
        _token: &LegacyAuthToken,
        _group: u32,
        _timeout_secs: u32,
    ) -> DeviceResult {
        self.record(DeviceCall::Other);
        Ok(())
    }

    fn post_enroll(&mut self) -> DeviceResult {
        self.record(DeviceCall::Other);
        Ok(())
    }

    fn authenticator_id(&mut self) -> u64 {
        self.record(DeviceCall::AuthenticatorId);
        77
    }

    fn cancel(&mut self) -> DeviceResult {
        self.record(DeviceCall::Cancel);
        if let Some((messages, message)) = &self.message_during_cancel {
            messages.send(*message).expect("the session loop receives the message");
        }
        Ok(())
    }

    fn enumerate(&mut self) -> DeviceResult {
        self.record(DeviceCall::Other);
        Ok(())
    }

    fn remove(&mut self, _group: u32, _finger: u32) -> DeviceResult {
        self.record(DeviceCall::Other);
        Ok(())
    }

    fn authenticate(&mut self, _operation_id: u64, _group: u32) -> DeviceResult {
        self.record(DeviceCall::Other);
        Ok(())
    }

    fn send_ext_command(&mut self, command: ExtCommand) -> DeviceResult {
        self.record(DeviceCall::Command(command));
        Ok(())
    }
}

/// A call that the session loop made on the session callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Error(Error, i32),
    Acquired(AcquiredInfo),
    AuthenticationFailed,
    LockoutTimed,
    LockoutCleared,
    AuthenticatorIdRetrieved(i64),
    SessionClosed,
    Other,
}

/// A session callback that sends every call to a channel.
struct Recorder(Mutex<Sender<Event>>);

impl Recorder {
    fn record(&self, event: Event) -> binder::Result<()> {
        let sent = self.0.lock().expect("a test thread panicked").send(event);
        sent.expect("the test receives the events");
        Ok(())
    }
}

impl Interface for Recorder {}

impl ISessionCallback for Recorder {
    fn onChallengeGenerated(&self, _challenge: i64) -> binder::Result<()> {
        self.record(Event::Other)
    }
    fn onChallengeRevoked(&self, _challenge: i64) -> binder::Result<()> {
        self.record(Event::Other)
    }
    fn onAcquired(&self, info: AcquiredInfo, _vendor_code: i32) -> binder::Result<()> {
        self.record(Event::Acquired(info))
    }
    fn onError(&self, error: Error, vendor_code: i32) -> binder::Result<()> {
        self.record(Event::Error(error, vendor_code))
    }
    fn onEnrollmentProgress(&self, _enrollment_id: i32, _remaining: i32) -> binder::Result<()> {
        self.record(Event::Other)
    }
    fn onAuthenticationSucceeded(
        &self,
        _enrollment_id: i32,
        _hat: &HardwareAuthToken,
    ) -> binder::Result<()> {
        self.record(Event::Other)
    }
    fn onAuthenticationFailed(&self) -> binder::Result<()> {
        self.record(Event::AuthenticationFailed)
    }
    fn onLockoutTimed(&self, _duration_millis: i64) -> binder::Result<()> {
        self.record(Event::LockoutTimed)
    }
    fn onLockoutPermanent(&self) -> binder::Result<()> {
        self.record(Event::Other)
    }
    fn onLockoutCleared(&self) -> binder::Result<()> {
        self.record(Event::LockoutCleared)
    }
    fn onInteractionDetected(&self) -> binder::Result<()> {
        self.record(Event::Other)
    }
    fn onEnrollmentsEnumerated(&self, _enrollment_ids: &[i32]) -> binder::Result<()> {
        self.record(Event::Other)
    }
    fn onEnrollmentsRemoved(&self, _enrollment_ids: &[i32]) -> binder::Result<()> {
        self.record(Event::Other)
    }
    fn onAuthenticatorIdRetrieved(&self, authenticator_id: i64) -> binder::Result<()> {
        self.record(Event::AuthenticatorIdRetrieved(authenticator_id))
    }
    fn onAuthenticatorIdInvalidated(&self, _new_authenticator_id: i64) -> binder::Result<()> {
        self.record(Event::Other)
    }
    fn onSessionClosed(&self) -> binder::Result<()> {
        self.record(Event::SessionClosed)
    }
}

/// A running session loop over a fake Goodix module and a temporary panel.
struct Harness {
    inbox: InboxSender,
    vendor_messages: VendorMessageSender,
    calls: Arc<Mutex<Vec<DeviceCall>>>,
    panel: Panel,
}

/// An open session of the [`Harness`] and the calls of its callback.
struct TestSession {
    id: SessionId,
    events: Receiver<Event>,
}

impl Harness {
    fn start(
        fod_ui: &str,
        timed_lockout: Duration,
        message_during_cancel: Option<VendorMessage>,
    ) -> Self {
        let panel = Panel::with_fod_ui(fod_ui);
        let inbox = Inbox::new().expect("creating the inbox failed");
        let vendor_messages = inbox.vendor_message_sender();
        let calls = Arc::default();
        let device = FakeDevice {
            calls: Arc::clone(&calls),
            message_during_cancel: message_during_cancel
                .map(|message| (vendor_messages.clone(), message)),
        };
        let sender = inbox.sender();
        let config = LoopConfig { panel_dir: panel.dir().to_owned(), timed_lockout };
        let _runs_until_the_test_ends =
            thread::spawn(move || SessionLoop::new(device, inbox, config).run());
        Self { inbox: sender, vendor_messages, calls, panel }
    }

    fn open(&self, user_id: i32) -> TestSession {
        let (events, received) = mpsc::channel();
        let callback: Strong<dyn ISessionCallback> =
            BnSessionCallback::new_binder(Recorder(Mutex::new(events)), BinderFeatures::default());
        let (opened, id) = mpsc::sync_channel(1);
        self.inbox.send(Input::Open { user_id, callback, opened }).expect("the loop runs");
        let id = id.recv().expect("the loop answers").expect("no session is open");
        TestSession { id, events: received }
    }

    fn send(&self, session: &TestSession, input: SessionInput) {
        self.inbox.send(Input::Session(session.id, input)).expect("the loop runs");
    }

    fn send_vendor(&self, message: VendorMessage) {
        self.vendor_messages.send(message).expect("the loop runs");
    }

    fn calls(&self) -> Vec<DeviceCall> {
        self.calls.lock().expect("a test thread panicked").clone()
    }
}

impl TestSession {
    fn next(&self) -> Event {
        self.events.recv().expect("the session reports the next event")
    }
}

fn failed_authentication() -> VendorMessage {
    VendorMessage::Authenticated {
        finger: Finger { group: 0, id: 0 },
        token: LegacyAuthToken {
            challenge: 0,
            user_id: 0,
            authenticator_id: 0,
            authenticator_type: 0,
            timestamp_ms: 0,
            hmac: [0; 32],
        },
    }
}

#[test]
fn starts_the_capture_once_thepanel_shows_the_fod_brightness() {
    let harness = Harness::start("1", TIMED_LOCKOUT, None);
    let session = harness.open(10);
    harness.send(&session, SessionInput::PointerDown);
    harness.send(&session, SessionInput::UiReady);
    harness.send(&session, SessionInput::Operation(Operation::GetAuthenticatorId));
    assert_eq!(session.next(), Event::AuthenticatorIdRetrieved(77));
    assert_eq!(
        harness.calls(),
        [
            DeviceCall::SetActiveGroup(10),
            DeviceCall::Command(ExtCommand::FingerDown),
            DeviceCall::AuthenticatorId,
            DeviceCall::Command(ExtCommand::FingerUp),
        ]
    );
}

#[test]
fn waits_for_the_overlay_of_the_touch_itself() {
    let harness = Harness::start("1", TIMED_LOCKOUT, None);
    let session = harness.open(0);
    harness.send(&session, SessionInput::PointerDown);
    harness.send(&session, SessionInput::UiReady);
    harness.send(&session, SessionInput::PointerUp);
    harness.send(&session, SessionInput::PointerDown);
    harness.send_vendor(VendorMessage::Acquired(VendorAcquired::Good));
    assert_eq!(session.next(), Event::Acquired(AcquiredInfo::GOOD));
    harness.send_vendor(VendorMessage::Acquired(VendorAcquired::Partial));
    assert_eq!(session.next(), Event::Acquired(AcquiredInfo::PARTIAL));
    assert!(!harness.calls().contains(&DeviceCall::Command(ExtCommand::FingerDown)));

    harness.send(&session, SessionInput::UiReady);
    harness.send(&session, SessionInput::Operation(Operation::GetAuthenticatorId));
    assert_eq!(session.next(), Event::AuthenticatorIdRetrieved(77));
    assert!(harness.calls().contains(&DeviceCall::Command(ExtCommand::FingerDown)));
}

#[test]
fn clears_a_timed_lockout_once_it_ends() {
    let harness = Harness::start("1", Duration::from_millis(20), None);
    let session = harness.open(0);
    for _ in 0..5 {
        harness.send_vendor(failed_authentication());
        assert_eq!(session.next(), Event::AuthenticationFailed);
    }
    assert_eq!(session.next(), Event::LockoutTimed);
    assert_eq!(session.next(), Event::LockoutCleared);
}

#[test]
fn clears_the_lockout_once_on_a_reset() {
    let harness = Harness::start("1", TIMED_LOCKOUT, None);
    let session = harness.open(0);
    for _ in 0..5 {
        harness.send_vendor(failed_authentication());
        assert_eq!(session.next(), Event::AuthenticationFailed);
    }
    assert_eq!(session.next(), Event::LockoutTimed);
    harness.send(&session, SessionInput::Operation(Operation::ResetLockout));
    harness.send(&session, SessionInput::Operation(Operation::GetAuthenticatorId));
    assert_eq!(session.next(), Event::LockoutCleared);
    assert_eq!(session.next(), Event::AuthenticatorIdRetrieved(77));
}

#[test]
fn forwards_nothing_to_a_closed_session() {
    let harness = Harness::start("1", TIMED_LOCKOUT, None);
    let closed = harness.open(0);
    harness.send(&closed, SessionInput::Close);
    assert_eq!(closed.next(), Event::SessionClosed);
    harness.send_vendor(failed_authentication());
    harness.send(&closed, SessionInput::Operation(Operation::GetAuthenticatorId));

    let next = harness.open(0);
    harness.send(&next, SessionInput::Operation(Operation::GetAuthenticatorId));
    assert_eq!(next.next(), Event::AuthenticatorIdRetrieved(77));
    assert!(closed.events.try_recv().is_err());
}

#[test]
fn reports_a_message_sent_during_cancel_before_the_cancellation() {
    let message = VendorMessage::Error(VendorError::HwUnavailable);
    let harness = Harness::start("1", TIMED_LOCKOUT, Some(message));
    let session = harness.open(0);
    harness.send(&session, SessionInput::Cancel);
    assert_eq!(session.next(), Event::Error(Error::HW_UNAVAILABLE, 0));
    assert_eq!(session.next(), Event::Error(Error::CANCELED, 0));
}

#[test]
fn reports_an_unreadablepanel_at_once() {
    let harness = Harness::start("1", TIMED_LOCKOUT, None);
    harness.panel.write("fod_ui", "");
    let session = harness.open(0);
    harness.send(&session, SessionInput::PointerDown);
    assert_eq!(session.next(), Event::Error(Error::UNABLE_TO_PROCESS, 0));
}
