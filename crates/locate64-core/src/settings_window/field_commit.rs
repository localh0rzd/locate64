//! The life of a field whose commit the host answers later (the schedule, a
//! Server's Public URL): typed, committed, queued while the host is busy,
//! sent, and back in the field when it did not work.

/// What such a field holds. The owner decides what differs from what the host
/// has, what is valid and when the host is free.
pub(super) struct FieldCommit<T> {
    /// The text that is not on its way: being typed, invalid or refused.
    typed: Option<T>,
    /// `typed` was not committed since it was typed.
    fresh: bool,
    /// Committed while the host was busy.
    queued: Option<T>,
    /// The call that is open.
    sent: Option<T>,
}

impl<T> Default for FieldCommit<T> {
    fn default() -> Self {
        FieldCommit {
            typed: None,
            fresh: false,
            queued: None,
            sent: None,
        }
    }
}

/// What the answer of the open call leaves to do.
pub(super) enum Answered<T> {
    /// A commit made meanwhile replaces what was sent, whatever became of it.
    Next(T),
    /// What was sent did not work.
    Failed(T),
    Done,
}

impl<T: Clone + PartialEq> FieldCommit<T> {
    /// The field was typed in.
    pub(super) fn edit(&mut self, value: T) {
        self.typed = Some(value);
        self.fresh = true;
    }

    pub(super) fn typed(&self) -> Option<&T> {
        self.typed.as_ref()
    }

    pub(super) fn queued(&self) -> Option<&T> {
        self.queued.as_ref()
    }

    pub(super) fn sent(&self) -> Option<&T> {
        self.sent.as_ref()
    }

    /// What the host has been or will be asked for.
    pub(super) fn on_the_way(&self) -> Option<&T> {
        self.queued.as_ref().or(self.sent.as_ref())
    }

    /// What the field shows instead of what the host has.
    pub(super) fn shown(&self) -> Option<&T> {
        self.typed.as_ref().or(self.on_the_way())
    }

    /// Whether leaving the field, now reading `value`, commits it: only text
    /// typed since it was last committed does.
    pub(super) fn needs_commit(&self, value: &T) -> bool {
        self.typed
            .as_ref()
            .is_some_and(|t| self.fresh || t != value)
    }

    /// Drops typed text that was committed and `held` says is there after all
    /// (an answer got lost): it is nothing to save anymore. Whether it did.
    pub(super) fn settle(&mut self, held: impl FnOnce(&T) -> bool) -> bool {
        let settled = !self.fresh && self.typed.as_ref().is_some_and(held);
        if settled {
            self.typed = None;
        }
        settled
    }

    /// `value` was committed and is not valid: it stays typed.
    pub(super) fn refuse(&mut self, value: T) {
        self.typed = Some(value);
        self.fresh = false;
    }

    /// The text is committed (or given up).
    pub(super) fn drop_typed(&mut self) {
        self.typed = None;
    }

    pub(super) fn queue(&mut self, value: T) {
        self.queued = Some(value);
    }

    pub(super) fn take_queued(&mut self) -> Option<T> {
        self.queued.take()
    }

    /// The host is asked for `value` now.
    pub(super) fn start(&mut self, value: T) {
        self.sent = Some(value);
    }

    /// The open call was answered; `None` when there was none.
    pub(super) fn answered(&mut self, ok: bool) -> Option<Answered<T>> {
        let sent = self.sent.take()?;
        Some(match self.queued.take() {
            Some(next) => Answered::Next(next),
            None if ok => Answered::Done,
            None => Answered::Failed(sent),
        })
    }

    /// `value` was not taken: it is in the field again, unless more was typed.
    pub(super) fn restore(&mut self, value: T) {
        if self.typed.is_none() {
            self.refuse(value);
        }
    }

    /// The open call gets no answer: whether it was taken is not known.
    pub(super) fn lost(&mut self) {
        let sent = self.sent.take();
        if let Some(value) = self.queued.take().or(sent) {
            self.restore(value);
        }
    }
}
