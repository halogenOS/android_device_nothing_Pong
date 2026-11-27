// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The inputs of the session loop: a channel whose every send also signals an eventfd, so the
//! loop can poll for inputs together with the panel.

use std::{
    os::fd::{AsFd, BorrowedFd},
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc,
    },
};

use log::error;
use nix::{
    errno::Errno,
    sys::eventfd::{EfdFlags, EventFd},
};

use crate::{session::Input, vendor::VendorMessage};

/// The receiving end, owned by the session loop.
pub struct Inbox {
    receiver: Receiver<Input>,
    sender: InboxSender,
}

/// The sending end, held by the binder objects of the service.
#[derive(Clone)]
pub struct InboxSender {
    sender: Sender<Input>,
    signal: Arc<EventFd>,
}

/// The sending end for the messages from the Goodix module.
#[derive(Clone)]
pub struct VendorMessageSender(InboxSender);

/// The session loop no longer receives inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the session loop stopped")]
pub struct LoopStopped;

impl Inbox {
    /// An empty inbox.
    ///
    /// # Errors
    ///
    /// The failed creation of the eventfd.
    pub fn new() -> nix::Result<Self> {
        let signal =
            EventFd::from_value_and_flags(0, EfdFlags::EFD_NONBLOCK | EfdFlags::EFD_CLOEXEC)?;
        let (sender, receiver) = mpsc::channel();
        Ok(Self { receiver, sender: InboxSender { sender, signal: Arc::new(signal) } })
    }

    /// A sender for the messages from the Goodix module.
    #[must_use]
    pub fn vendor_message_sender(&self) -> VendorMessageSender {
        VendorMessageSender(self.sender.clone())
    }

    pub(crate) fn sender(&self) -> InboxSender {
        self.sender.clone()
    }

    /// The descriptor that becomes readable once an input was sent.
    pub(crate) fn signal(&self) -> BorrowedFd<'_> {
        self.sender.signal.as_fd()
    }

    /// Clears the signal. An input sent after this signals the next poll.
    pub(crate) fn clear_signal(&self) {
        match self.sender.signal.read() {
            Ok(_signal_count) => {}
            Err(Errno::EAGAIN) => {}
            Err(errno) => error!("Cannot clear the input signal: {errno}"),
        }
    }

    /// The next input sent, or `None` if every input was taken.
    pub(crate) fn next_input(&self) -> Option<Input> {
        self.receiver.try_recv().ok()
    }
}

impl InboxSender {
    /// Sends `input` to the session loop.
    ///
    /// # Errors
    ///
    /// [`LoopStopped`] if the session loop ended.
    pub(crate) fn send(&self, input: Input) -> Result<(), LoopStopped> {
        self.sender.send(input).map_err(|_unreceived| LoopStopped)?;
        if let Err(errno) = self.signal.write(1) {
            error!("Cannot signal the session loop: {errno}");
        }
        Ok(())
    }
}

impl VendorMessageSender {
    /// Sends `message` to the session loop.
    ///
    /// # Errors
    ///
    /// [`LoopStopped`] if the session loop ended.
    pub fn send(&self, message: VendorMessage) -> Result<(), LoopStopped> {
        self.0.send(Input::Vendor(message))
    }
}
