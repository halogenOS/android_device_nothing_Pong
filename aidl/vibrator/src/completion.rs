// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The completion callbacks, called once `libaacvibrator` played a request.

use std::{
    cmp::Ordering,
    collections::{binary_heap::PeekMut, BinaryHeap},
    io,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Instant,
};

use crate::haptics::PlayTime;

/// The thread that calls each completion callback when its request has played. The thread ends
/// when the notifier is dropped.
pub struct CompletionNotifier {
    sender: Sender<Completion>,
}

struct Completion {
    due: Instant,
    notify: Box<dyn FnOnce() + Send>,
}

impl CompletionNotifier {
    pub fn start() -> io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("vibrator-completion".into())
            .spawn(move || notify_when_due(&receiver))
            .map(|_ends_when_the_sender_drops| Self { sender })
    }

    /// Calls `notify` once `play_time` has passed.
    pub fn notify_after(&self, play_time: PlayTime, notify: impl FnOnce() + Send + 'static) {
        let completion =
            Completion { due: Instant::now() + play_time.duration(), notify: Box::new(notify) };
        self.sender.send(completion).expect("the completion thread runs while its sender exists");
    }
}

/// Orders completions by due time, the earliest first, as [`BinaryHeap`] pops the greatest.
impl Ord for Completion {
    fn cmp(&self, other: &Self) -> Ordering {
        other.due.cmp(&self.due)
    }
}

impl PartialOrd for Completion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Completion {
    fn eq(&self, other: &Self) -> bool {
        self.due == other.due
    }
}

impl Eq for Completion {}

fn notify_when_due(receiver: &Receiver<Completion>) {
    let mut pending = BinaryHeap::new();
    loop {
        let next_completion = match pending.peek() {
            Some(Completion { due, .. }) => {
                receiver.recv_timeout(due.saturating_duration_since(Instant::now()))
            }
            None => receiver.recv().map_err(RecvTimeoutError::from),
        };
        match next_completion {
            Ok(completion) => pending.push(completion),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        notify_due(&mut pending, Instant::now());
    }
}

fn notify_due(pending: &mut BinaryHeap<Completion>, now: Instant) {
    while let Some(next) = pending.peek_mut().filter(|next| next.due <= now) {
        (PeekMut::pop(next).notify)();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn completion(due: Instant, id: u64, id_sender: &Sender<u64>) -> Completion {
        let id_sender = id_sender.clone();
        Completion {
            due,
            notify: Box::new(move || id_sender.send(id).expect("the test receives the ids")),
        }
    }

    #[test]
    fn notifies_the_due_completions_in_due_order() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let (id_sender, ids) = mpsc::channel();
        let mut pending: BinaryHeap<_> =
            [30, 10, 20].map(|millis| completion(at(millis), millis, &id_sender)).into();

        notify_due(&mut pending, at(20));
        assert_eq!(ids.try_iter().collect::<Vec<_>>(), [10, 20]);
        notify_due(&mut pending, at(30));
        assert_eq!(ids.try_iter().collect::<Vec<_>>(), [30]);
        assert!(pending.is_empty());
    }

    #[test]
    fn notifies_a_received_completion_once_due() {
        let notifier = CompletionNotifier::start().expect("the thread starts");
        let (id_sender, ids) = mpsc::channel();
        notifier.notify_after(PlayTime::from_millis(0), move || {
            id_sender.send(1).expect("the test receives the id");
        });
        assert_eq!(ids.recv(), Ok(1));
    }

    #[test]
    fn ends_when_the_sender_is_dropped() {
        let (sender, receiver) = mpsc::channel();
        let worker = thread::spawn(move || notify_when_due(&receiver));
        drop(sender);
        assert!(worker.join().is_ok());
    }
}
