// SPDX-FileCopyrightText: 2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The binder objects for a session and the cancellation signals for its operations. Each call
//! becomes an input of the session loop.

use android_hardware_biometrics_common::aidl::android::hardware::biometrics::common::{
    ICancellationSignal::{BnCancellationSignal, ICancellationSignal},
    OperationContext::OperationContext,
};
use android_hardware_biometrics_fingerprint::aidl::android::hardware::biometrics::fingerprint::{
    ISession::ISession, PointerContext::PointerContext,
};
use android_hardware_keymaster::aidl::android::hardware::keymaster::HardwareAuthToken::HardwareAuthToken;
use binder::{BinderFeatures, ExceptionCode, Interface, Status, Strong};

use crate::{
    auth_token::LegacyAuthToken,
    inbox::InboxSender,
    session::{Input, Operation, SessionId, SessionInput},
};

/// The binder object for an open session.
pub struct SessionBinder {
    id: SessionId,
    inbox: InboxSender,
}

/// The cancellation signal for an operation, which cancels the operation running in its session.
struct CancellationSignal {
    id: SessionId,
    inbox: InboxSender,
}

impl SessionBinder {
    pub fn new(id: SessionId, inbox: InboxSender) -> Self {
        Self { id, inbox }
    }

    fn send(&self, input: SessionInput) -> binder::Result<()> {
        send(&self.inbox, self.id, input)
    }

    fn start(&self, operation: Operation) -> binder::Result<Strong<dyn ICancellationSignal>> {
        self.send(SessionInput::Operation(operation))?;
        let signal = CancellationSignal { id: self.id, inbox: self.inbox.clone() };
        Ok(BnCancellationSignal::new_binder(signal, BinderFeatures::default()))
    }
}

fn send(inbox: &InboxSender, id: SessionId, input: SessionInput) -> binder::Result<()> {
    inbox
        .send(Input::Session(id, input))
        .map_err(|_stopped| Status::new_exception(ExceptionCode::ILLEGAL_STATE, None))
}

impl Interface for SessionBinder {}

impl ISession for SessionBinder {
    fn generateChallenge(&self) -> binder::Result<()> {
        self.send(SessionInput::Operation(Operation::GenerateChallenge))
    }

    fn revokeChallenge(&self, challenge: i64) -> binder::Result<()> {
        self.send(SessionInput::Operation(Operation::RevokeChallenge(challenge)))
    }

    fn enroll(&self, hat: &HardwareAuthToken) -> binder::Result<Strong<dyn ICancellationSignal>> {
        self.start(Operation::Enroll(LegacyAuthToken::try_from(hat)))
    }

    fn authenticate(&self, operation_id: i64) -> binder::Result<Strong<dyn ICancellationSignal>> {
        self.start(Operation::Authenticate(operation_id))
    }

    fn detectInteraction(&self) -> binder::Result<Strong<dyn ICancellationSignal>> {
        self.start(Operation::DetectInteraction)
    }

    fn enumerateEnrollments(&self) -> binder::Result<()> {
        self.send(SessionInput::Operation(Operation::EnumerateEnrollments))
    }

    fn removeEnrollments(&self, enrollment_ids: &[i32]) -> binder::Result<()> {
        self.send(SessionInput::Operation(Operation::RemoveEnrollments(enrollment_ids.to_vec())))
    }

    fn getAuthenticatorId(&self) -> binder::Result<()> {
        self.send(SessionInput::Operation(Operation::GetAuthenticatorId))
    }

    fn invalidateAuthenticatorId(&self) -> binder::Result<()> {
        self.send(SessionInput::Operation(Operation::InvalidateAuthenticatorId))
    }

    fn resetLockout(&self, _hat: &HardwareAuthToken) -> binder::Result<()> {
        self.send(SessionInput::Operation(Operation::ResetLockout))
    }

    fn close(&self) -> binder::Result<()> {
        self.send(SessionInput::Close)
    }

    fn onPointerDown(
        &self,
        _pointer_id: i32,
        _x: i32,
        _y: i32,
        _minor: f32,
        _major: f32,
    ) -> binder::Result<()> {
        self.send(SessionInput::PointerDown)
    }

    fn onPointerUp(&self, _pointer_id: i32) -> binder::Result<()> {
        self.send(SessionInput::PointerUp)
    }

    fn onUiReady(&self) -> binder::Result<()> {
        self.send(SessionInput::UiReady)
    }

    fn authenticateWithContext(
        &self,
        operation_id: i64,
        _context: &OperationContext,
    ) -> binder::Result<Strong<dyn ICancellationSignal>> {
        self.authenticate(operation_id)
    }

    fn enrollWithContext(
        &self,
        hat: &HardwareAuthToken,
        _context: &OperationContext,
    ) -> binder::Result<Strong<dyn ICancellationSignal>> {
        self.enroll(hat)
    }

    fn detectInteractionWithContext(
        &self,
        _context: &OperationContext,
    ) -> binder::Result<Strong<dyn ICancellationSignal>> {
        self.detectInteraction()
    }

    fn onPointerDownWithContext(&self, _context: &PointerContext) -> binder::Result<()> {
        self.send(SessionInput::PointerDown)
    }

    fn onPointerUpWithContext(&self, _context: &PointerContext) -> binder::Result<()> {
        self.send(SessionInput::PointerUp)
    }

    fn onContextChanged(&self, _context: &OperationContext) -> binder::Result<()> {
        Ok(())
    }

    fn onPointerCancelWithContext(&self, _context: &PointerContext) -> binder::Result<()> {
        Ok(())
    }

    fn setIgnoreDisplayTouches(&self, _should_ignore: bool) -> binder::Result<()> {
        Ok(())
    }
}

impl Interface for CancellationSignal {}

impl ICancellationSignal for CancellationSignal {
    fn cancel(&self) -> binder::Result<()> {
        send(&self.inbox, self.id, SessionInput::Cancel)
    }
}
