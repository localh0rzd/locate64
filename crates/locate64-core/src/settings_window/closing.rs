//! Pending work, the footer and closing (spec `settings-save`, ADR-0019).
//!
//! **Pending** is what the user has entered and the window has not saved:
//! [`PendingWork`] names each kind. While there is none the footer reads Close,
//! otherwise Save. Save commits and submits all of it, waits for the answers
//! and closes the window if nothing is left; closing any other way asks first.

use super::{
    AdminAction, AdminCall, AdminFailure, AdminOutcome, DatabaseDraft, DatabaseRowId, FieldId,
    PublicUrlAction, RemapChange, RootRowId, SettingsWindow, SettingsWindowCommand,
    SettingsWindowEvent, WebLinkScope,
};
use crate::TransformPreset;
use crate::message::{Message, MessageArg};

/// What the footer's button reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub enum FooterButton {
    /// Nothing is pending (neutral).
    #[default]
    Close,
    /// Something is pending (accent).
    Save,
}

/// The window's footer. Its button sends `FooterPressed`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct FooterView {
    /// What the button reads.
    pub button: FooterButton,
    /// The window closes once the answers are in (`settings-footer-saving`);
    /// the button does nothing meanwhile.
    pub saving: Option<Message>,
}

/// "Save your changes before closing?": the host offers Keep editing, Discard
/// and Save, and answers with `CloseQuestionAnswered`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize))]
pub struct CloseQuestionView {
    /// The question (`settings-close-question`).
    pub question: Message,
    /// What was pending when it was asked, one line each
    /// (`settings-pending-*`).
    pub pending: Vec<Message>,
}

/// The answer to the close question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "json", derive(serde::Serialize, serde::Deserialize))]
pub enum CloseAnswer {
    /// Exactly what the footer's Save does.
    Save,
    /// Drop the typed text and the open forms, then close.
    Discard,
    /// Stay.
    KeepEditing,
}

impl SettingsWindowEvent {
    /// A commit a field makes by itself when the keyboard leaves it. A new
    /// field that commits this way is listed here, once, for both apps.
    pub fn is_field_commit(&self) -> bool {
        matches!(
            self,
            Self::FieldCommitted { .. }
                | Self::HistoryLimitCommitted
                | Self::ThumbnailNetworkLimitCommitted
                | Self::ThumbnailMountLimitSet { .. }
                | Self::ScheduleSetRequested { .. }
                | Self::AdminPublicUrlSet { .. }
                | Self::WebLinkEdited { .. }
                | Self::RemapRuleEdited { .. }
        )
    }
}

impl SettingsWindow {
    /// Whether `event` must not reach the model now. A field loses the
    /// keyboard to the close question, which is not the user leaving it: its
    /// commit would write what Discard then has to drop. What was typed stays
    /// pending.
    ///
    /// What a host does with such a commit is its own matter: the desktop
    /// drops it, the web keeps it and sends it when the field is left again.
    pub fn holds_back(&self, event: &SettingsWindowEvent) -> bool {
        self.close_question.is_some() && event.is_field_commit()
    }
}

/// An inline form the window holds for its host, and the call it was last
/// sent as (until it is edited again or answered).
pub(super) struct FormDraft<F, A> {
    pub(super) form: F,
    pub(super) sent: Option<A>,
}

impl<F, A> FormDraft<F, A> {
    pub(super) fn new(form: F) -> Self {
        FormDraft { form, sent: None }
    }
}

/// Closing was asked for: the window closes when the writes and these calls
/// are answered, unless something is still pending then.
#[derive(Default)]
pub(super) struct Closing {
    awaiting: Vec<Awaited>,
    /// An answer was not a success.
    pub(super) failed: bool,
}

/// An answer a close waits for, apart from those of the config writes.
enum Awaited {
    /// Of a call to a Server's admin API.
    Admin { server: String, call: AdminCall },
    /// Of the change of a Server's Global exclusions that was on its way when
    /// Save found another pattern typed: that one is sent after it.
    ExclusionAhead { server: String, call: AdminCall },
}

/// One thing that is pending. A new kind of pending work joins here: what
/// makes it pending ([`SettingsWindow::pending`]), its line in the close
/// question, how Save commits it and how Discard drops it.
enum PendingWork {
    /// Typed text of a Database's field, or edits of it that were refused or
    /// not written.
    Database(DatabaseRowId),
    HistoryLimit,
    NetworkLimit,
    /// The "add a per-mount limit" fields.
    MountLimit,
    /// The schedule's text.
    Schedule,
    PublicUrl(String),
    GlobalExclusion,
    /// Text in a Root's "add exclusion" field.
    RootExclusion(RootRowId),
    ServerGlobalExclusion(String),
    RemapRule(String),
    /// Rows or the add form of one of a Server's Web link lists.
    WebLinks(String, WebLinkScope),
    ServerDatabaseForm(String),
    /// The edited suggested Remap rules of a Server's Database.
    ServerRemapSuggestions(String, String),
    AccessRuleForm(String),
    /// A Server's "Add User" form.
    NewUser(String),
    /// The password typed for a reset: Server and User.
    PasswordReset(String, String),
    /// A change of the config file that could not be written.
    Unwritten,
}

impl SettingsWindow {
    fn pending(&self) -> Vec<PendingWork> {
        let mut pending: Vec<PendingWork> = self
            .databases
            .iter()
            .filter(|d| d.live() && (!self.typed_fields(d.id).is_empty() || row_unwritten(d)))
            .map(|d| PendingWork::Database(d.id))
            .collect();
        for (field, work) in [
            (FieldId::HistoryLimit, PendingWork::HistoryLimit),
            (FieldId::NetworkLimit, PendingWork::NetworkLimit),
        ] {
            if self.limit_pending(&field) {
                pending.push(work);
            }
        }
        if self.preferences.mount_limit_pending() {
            pending.push(PendingWork::MountLimit);
        }
        if self.schedule.is_pending() {
            pending.push(PendingWork::Schedule);
        }
        if !self.global_add_text.trim().is_empty() {
            pending.push(PendingWork::GlobalExclusion);
        }
        pending.extend(
            self.databases
                .iter()
                .filter(|d| d.live())
                .flat_map(|d| &d.roots)
                .filter(|r| {
                    self.exclude_texts
                        .get(&r.id)
                        .is_some_and(|t| !t.trim().is_empty())
                })
                .map(|r| PendingWork::RootExclusion(r.id)),
        );
        pending.extend(self.admin.pending_public_urls().map(PendingWork::PublicUrl));
        pending.extend(
            self.admin
                .pending_exclusions()
                .map(PendingWork::ServerGlobalExclusion),
        );
        pending.extend(
            self.remap
                .pending(&self.remap_servers())
                .into_iter()
                .map(PendingWork::RemapRule),
        );
        pending.extend(
            self.web_links
                .pending(&self.web_links_servers())
                .into_iter()
                .map(|(server, scope)| PendingWork::WebLinks(server, scope)),
        );
        pending.extend(
            self.admin
                .pending_database_forms()
                .map(PendingWork::ServerDatabaseForm),
        );
        pending.extend(
            self.admin
                .pending_remap_suggestions()
                .map(|(server, name)| PendingWork::ServerRemapSuggestions(server, name)),
        );
        pending.extend(
            self.admin
                .pending_access_forms()
                .map(PendingWork::AccessRuleForm),
        );
        pending.extend(self.admin.pending_new_users().map(PendingWork::NewUser));
        pending.extend(
            self.admin
                .pending_password_resets()
                .map(|(server, user)| PendingWork::PasswordReset(server, user)),
        );
        if self.write_error.is_some() && self.pending_writes.is_empty() {
            pending.push(PendingWork::Unwritten);
        }
        pending
    }

    fn pending_line(&self, work: &PendingWork) -> Message {
        let with = |id, arg, value: &str| Message {
            id,
            args: vec![(arg, MessageArg::Text(value.to_string()))],
        };
        let database = |found: &dyn Fn(&DatabaseDraft) -> bool| {
            let name = self
                .databases
                .iter()
                .find(|d| found(d))
                .map(|d| d.state.name.as_str())
                .unwrap_or_default();
            with("settings-pending-database", "name", name)
        };
        match work {
            PendingWork::Database(row) => database(&|d| d.id == *row),
            PendingWork::RootExclusion(root) => {
                database(&|d| d.roots.iter().any(|r| r.id == *root))
            }
            PendingWork::HistoryLimit => Message::plain("settings-pending-history-limit"),
            PendingWork::NetworkLimit => Message::plain("settings-pending-network-limit"),
            PendingWork::MountLimit => Message::plain("settings-pending-mount-limit"),
            PendingWork::Schedule => Message::plain("settings-pending-schedule"),
            PendingWork::PublicUrl(server) => with("settings-pending-public-url", "server", server),
            PendingWork::GlobalExclusion => Message::plain("settings-pending-global-exclusion"),
            PendingWork::ServerGlobalExclusion(server) => {
                with("settings-pending-server-global-exclusion", "server", server)
            }
            PendingWork::RemapRule(server) => with("settings-pending-remap-rule", "server", server),
            PendingWork::WebLinks(server, _) => with("settings-pending-web-link", "server", server),
            PendingWork::ServerDatabaseForm(server) => {
                with("settings-pending-database-form", "server", server)
            }
            PendingWork::ServerRemapSuggestions(server, name) => Message {
                id: "settings-pending-remap-suggestions",
                args: vec![
                    ("database", MessageArg::Text(name.clone())),
                    ("server", MessageArg::Text(server.clone())),
                ],
            },
            PendingWork::AccessRuleForm(server) => {
                with("settings-pending-access-rule-form", "server", server)
            }
            PendingWork::NewUser(server) => with("settings-pending-new-user", "server", server),
            PendingWork::PasswordReset(server, name) => Message {
                id: "settings-pending-password-reset",
                args: vec![
                    ("name", MessageArg::Text(name.clone())),
                    ("server", MessageArg::Text(server.clone())),
                ],
            },
            PendingWork::Unwritten => Message::plain("settings-pending-unwritten"),
        }
    }

    fn limit_pending(&self, field: &FieldId) -> bool {
        let Some(typed) = self.preferences.typed_limit(field) else {
            return false;
        };
        let limits = self.preferences.limits(&self.applied);
        let committed = if *field == FieldId::HistoryLimit {
            limits.0
        } else {
            limits.1
        };
        self.conflicts.contains(field) || typed.trim() != committed.to_string()
    }

    pub(super) fn footer_view(&self) -> FooterView {
        FooterView {
            button: if self.pending().is_empty() {
                FooterButton::Close
            } else {
                FooterButton::Save
            },
            saving: self
                .closing
                .is_some()
                .then(|| Message::plain("settings-footer-saving")),
        }
    }

    pub(super) fn footer_pressed(&mut self) {
        if self.closing.is_none() {
            self.save_and_close();
        }
    }

    /// Esc, the title bar's ×, the web's backdrop.
    ///
    /// A close under way stops waiting, so that an answer that never comes
    /// cannot lock the window: what is still pending (a form whose Server is
    /// silent) is asked about, and with nothing pending (a config write not
    /// answered) the window closes at once, unless an Index deletion hangs on
    /// that answer, or natively a Web links list queued behind a store: the
    /// desktop drops answers once closed. Its calls time out by themselves, so
    /// a silent Server holds the window only until then. A store already on its
    /// way does not hold it: one the Server then fails is lost, and nobody is
    /// told.
    pub(super) fn close_requested(&mut self) {
        let waiting = self.closing.take().is_some();
        let mut pending = self.pending();
        // a commit still queued is lost when the window goes now
        self.asked_queued = waiting;
        if waiting {
            if self.schedule.has_queued() {
                pending.push(PendingWork::Schedule);
            }
            pending.extend(self.admin.queued_public_urls().map(PendingWork::PublicUrl));
        }
        let mut lines: Vec<Message> = Vec::new();
        for work in pending {
            let line = self.pending_line(&work);
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        if !lines.is_empty() {
            self.close_question = Some(CloseQuestionView {
                question: Message::plain("settings-close-question"),
                pending: lines,
            });
        } else if waiting && !self.owes_index_deletions() && !self.owes_web_links() {
            self.close_now();
        } else {
            self.save_and_close();
        }
    }

    /// Whether an Index the user confirmed deleting is still to be asked for,
    /// which only the answers of the writes make happen.
    fn owes_index_deletions(&self) -> bool {
        !self.landed_deletions.is_empty()
            || self
                .pending_writes
                .iter()
                .any(|w| !w.delete_indexes.is_empty())
    }

    /// Whether a committed list is still to be sent, which only an answer of
    /// the Server makes happen; the web's model outlives its dialog.
    fn owes_web_links(&self) -> bool {
        !self.web && self.web_links.queued(&self.web_links_servers())
    }

    pub(super) fn close_question_answered(&mut self, answer: CloseAnswer) {
        if self.close_question.take().is_none() {
            return;
        }
        match answer {
            CloseAnswer::Save => self.save_and_close(),
            CloseAnswer::Discard => {
                if std::mem::take(&mut self.asked_queued) {
                    self.schedule.drop_queued();
                    self.admin.drop_queued_public_urls();
                }
                self.discard_pending();
                self.closing = Some(Closing::default());
                self.finish_close();
            }
            CloseAnswer::KeepEditing => {}
        }
    }

    /// Commits every pending field and submits every form with content, then
    /// closes once the answers are in.
    fn save_and_close(&mut self) {
        self.close_question = None;
        self.closing = Some(Closing::default());
        let mut pending = self.pending();
        // the limits first: whatever writes the document then has them
        pending.sort_by_key(|w| {
            !matches!(
                w,
                PendingWork::HistoryLimit | PendingWork::NetworkLimit | PendingWork::MountLimit
            )
        });
        for work in pending {
            self.save_work(work);
        }
        // empty forms are not pending: they just close
        self.admin.drop_empty_forms();
        if !self.remap.draft_typed() {
            self.remap.cancel_draft();
        }
        self.save();
        self.finish_close();
    }

    fn save_work(&mut self, work: PendingWork) {
        match work {
            PendingWork::Database(row) => {
                // a field in conflict is the user's to decide
                let fields: Vec<FieldId> = self
                    .typed_fields(row)
                    .into_iter()
                    .filter(|f| !self.conflicts.contains(f))
                    .collect();
                for field in fields {
                    self.take_typing(&field);
                }
            }
            PendingWork::HistoryLimit => self.commit_typed_limit(FieldId::HistoryLimit),
            PendingWork::NetworkLimit => self.commit_typed_limit(FieldId::NetworkLimit),
            // into the document `save` writes
            PendingWork::MountLimit => {
                self.preferences.save_mount_limit(&mut self.applied);
            }
            PendingWork::Schedule => self.commands.extend(self.schedule.save()),
            PendingWork::PublicUrl(server) => {
                let action = self.admin.public_url_save(&server);
                self.admin_call(&server, action);
            }
            PendingWork::GlobalExclusion => {
                let pattern = self.global_add_text.clone();
                self.handle(SettingsWindowEvent::GlobalExcludeAdded { pattern });
            }
            PendingWork::RootExclusion(root) => {
                let glob = self.exclude_texts.get(&root).cloned().unwrap_or_default();
                self.handle(SettingsWindowEvent::ExcludeAdded { root, glob });
            }
            PendingWork::ServerGlobalExclusion(server) => self.submit_server_exclusion(&server),
            PendingWork::RemapRule(server) => self.submit_remap_rules(&server),
            PendingWork::WebLinks(server, scope) => {
                let command = self.web_links.save(&server, scope);
                self.commands.extend(command);
            }
            PendingWork::ServerDatabaseForm(server) => self.submit_database_form(&server),
            PendingWork::ServerRemapSuggestions(server, name) => {
                self.submit_remap_suggestions(&server, &name)
            }
            PendingWork::AccessRuleForm(server) => self.submit_access_form(&server),
            PendingWork::NewUser(server) => {
                let (send, wait) = self.admin.submit_new_user(&server);
                self.send_and_await_call(&server, send, wait);
            }
            PendingWork::PasswordReset(server, _) => {
                let (send, wait) = self.admin.submit_password_reset(&server);
                self.send_and_await_call(&server, send, wait);
            }
            // the save that follows tries the write again
            PendingWork::Unwritten => {}
        }
    }

    /// Commits a limit being typed, into the document `save` writes.
    fn commit_typed_limit(&mut self, field: FieldId) {
        if self.conflicts.contains(&field) {
            return;
        }
        let before = self.preferences.limits(&self.applied);
        if field == FieldId::HistoryLimit {
            if self.preferences.typed_limit_valid(&field) {
                self.chosen.history_limit = true;
                self.preferences.commit_history_limit(&mut self.applied);
            }
        } else {
            self.preferences.commit_network_limit(&mut self.applied);
        }
        if self.web && self.preferences.limits(&self.applied) != before {
            self.preferences_changed();
        }
    }

    fn submit_server_exclusion(&mut self, server: &str) {
        let Some(d) = self.admin.databases(server) else {
            return;
        };
        let (send, wait) = d.submit_exclusion();
        // waiting without sending: a change is on its way already
        if send.is_none()
            && let (Some(closing), Some(action)) = (&mut self.closing, wait.clone())
        {
            closing.awaiting.push(Awaited::ExclusionAhead {
                server: server.to_string(),
                call: AdminAction::Databases(action).call(),
            });
            return;
        }
        self.send_and_await(
            server,
            send.map(AdminAction::Databases),
            wait.map(AdminAction::Databases),
        );
    }

    fn submit_remap_rules(&mut self, server: &str) {
        // the add first: a later accepted change would clear its reason
        if let Some((from, to)) = self.remap.new_rule(server) {
            self.handle(SettingsWindowEvent::RemapRuleAdded {
                server: server.to_string(),
                from,
                to,
            });
        }
        if self.remap.draft_typed() && self.remap.draft_rule().is_some_and(|(s, _)| s == server) {
            self.handle(SettingsWindowEvent::RemapRuleDraftConfirmed);
        }
        // one at a time: an accepted edit changes the rules
        let mut tried = 0;
        while let Some(rules) = self.remap_rules(server) {
            let edits = self.remap.typed_edits(server, &rules);
            let Some((index, text)) = edits.get(tried).cloned() else {
                break;
            };
            self.remap_change(server, RemapChange::Edit(index, text));
            if self.remap.typed_edits(server, &rules).len() == edits.len() {
                tried += 1;
            }
        }
    }

    fn submit_database_form(&mut self, server: &str) {
        if let Some(d) = self.admin.databases(server) {
            let (send, wait) = d.submit_form();
            self.send_and_await(
                server,
                send.map(AdminAction::Databases),
                wait.map(AdminAction::Databases),
            );
        }
    }

    fn submit_remap_suggestions(&mut self, server: &str, database: &str) {
        if let Some(d) = self.admin.databases(server) {
            let (send, wait) = d.submit_remap(database);
            self.send_and_await(
                server,
                send.map(AdminAction::Databases),
                wait.map(AdminAction::Databases),
            );
        }
    }

    fn submit_access_form(&mut self, server: &str) {
        if let Some(a) = self.admin.access(server) {
            let (send, wait) = a.submit_form();
            self.send_and_await(
                server,
                send.map(AdminAction::Access),
                wait.map(AdminAction::Access),
            );
        }
    }

    /// Sends a call, if there is one to send, and waits for `wait`'s answer
    /// (that call, or the one already on its way).
    fn send_and_await(
        &mut self,
        server: &str,
        send: Option<AdminAction>,
        wait: Option<AdminAction>,
    ) {
        let wait = wait.map(|a| a.call());
        self.send_and_await_call(server, send, wait);
    }

    fn send_and_await_call(
        &mut self,
        server: &str,
        send: Option<AdminAction>,
        wait: Option<AdminCall>,
    ) {
        self.admin_call(server, send);
        if let (Some(closing), Some(call)) = (&mut self.closing, wait) {
            closing.awaiting.push(Awaited::Admin {
                server: server.to_string(),
                call,
            });
        }
    }

    /// A write the close waits for did not work: the window stays open.
    pub(super) fn close_failed(&mut self) {
        if let Some(closing) = &mut self.closing {
            closing.failed = true;
        }
    }

    /// The calls open to the Server get no answer: a close waiting for one of
    /// them is over, and the window stays.
    pub(super) fn close_calls_lost(&mut self, server: &str) {
        if let Some(closing) = &mut self.closing {
            let before = closing.awaiting.len();
            closing.awaiting.retain(|awaited| match awaited {
                Awaited::Admin { server: s, .. } | Awaited::ExclusionAhead { server: s, .. } => {
                    s != server
                }
            });
            closing.failed |= closing.awaiting.len() != before;
        }
        self.finish_close();
    }

    /// Takes the answer of a call the close waits for.
    pub(super) fn close_answered(
        &mut self,
        server: &str,
        call: &AdminCall,
        result: &Result<AdminOutcome, AdminFailure>,
    ) {
        // the form's newer text went out after this answer: that one's counts
        if self.admin.user_form_call_open(server, call) {
            return;
        }
        let Some(closing) = &mut self.closing else {
            return;
        };
        // not in `awaiting`: `finish_close` waits for any Set of a Public URL
        closing.failed |= matches!(call, AdminCall::PublicUrl(PublicUrlAction::Set { .. }))
            && self
                .admin
                .public_url_failed(server)
                // signed out: the address went with the Server's state
                .unwrap_or(result.is_err());
        let Some(i) = closing.awaiting.iter().position(|awaited| match awaited {
            Awaited::Admin { server: s, call: c }
            | Awaited::ExclusionAhead { server: s, call: c } => s == server && c == call,
        }) else {
            return;
        };
        let answered = closing.awaiting.remove(i);
        let failed = matches!(result, Err(_) | Ok(AdminOutcome::Rejected(_)));
        closing.failed |= failed;
        // after a failure the window stays open: the reason is to be seen
        if let Awaited::ExclusionAhead { server, .. } = answered
            && !failed
            && self.admin.pending_exclusions().any(|s| s == server)
        {
            self.submit_server_exclusion(&server);
        }
    }

    /// A Web links store was answered: a close waits for those too.
    pub(super) fn web_link_answered(&mut self, failed: bool) {
        if let Some(closing) = &mut self.closing {
            closing.failed |= failed;
            self.finish_close();
        }
    }

    /// Closes the window once it was asked to, no write or awaited call is
    /// in flight and nothing is pending (the Index deletions of the writes are
    /// queued by then).
    pub(super) fn finish_close(&mut self) {
        self.flush_landed_deletions();
        let Some(closing) = &self.closing else {
            return;
        };
        if !self.pending_writes.is_empty()
            || !closing.awaiting.is_empty()
            || self.schedule.changing()
            || self.admin.public_url_saving()
            || self.web_links.storing(&self.web_links_servers())
        {
            return;
        }
        let failed = closing.failed;
        self.closing = None;
        if !failed && self.pending().is_empty() {
            self.close_now();
        }
    }

    fn close_now(&mut self) {
        self.flush_landed_deletions();
        self.drop_forms();
        self.commands.push(SettingsWindowCommand::CloseWindow);
    }

    /// The inline forms go (they are empty, or their host's window went).
    pub(super) fn drop_forms(&mut self) {
        self.admin.drop_forms();
        self.remap.cancel_draft();
        self.web_links.discard_all();
    }

    /// Drops everything pending; nothing is written for it.
    fn discard_pending(&mut self) {
        for work in self.pending() {
            self.discard_work(work);
        }
        // what is left over was not pending: empty forms and rows
        self.typing.clear();
        self.conflicts.clear();
        self.global_add_text.clear();
        self.global_error = None;
        self.exclude_texts.clear();
        self.drop_forms();
        self.databases.retain(|d| d.applied.is_some());
    }

    fn discard_work(&mut self, work: PendingWork) {
        match work {
            PendingWork::Database(row) => {
                for field in self.typed_fields(row) {
                    self.typing.remove(&field);
                    self.conflicts.remove(&field);
                }
                self.revert_row(row);
            }
            PendingWork::HistoryLimit => self.discard_typed_limit(FieldId::HistoryLimit),
            PendingWork::NetworkLimit => self.discard_typed_limit(FieldId::NetworkLimit),
            PendingWork::MountLimit => self.preferences.drop_mount_limit(),
            PendingWork::Schedule => self.schedule.discard(),
            PendingWork::PublicUrl(server) => self.admin.public_url_discard(&server),
            PendingWork::GlobalExclusion => {
                self.global_add_text.clear();
                self.global_error = None;
            }
            PendingWork::RootExclusion(root) => {
                self.exclude_texts.remove(&root);
            }
            PendingWork::ServerGlobalExclusion(server) => {
                if let Some(d) = self.admin.databases(&server) {
                    d.discard_exclusion_text();
                }
            }
            PendingWork::RemapRule(server) => self.remap.discard_typed(&server),
            PendingWork::WebLinks(server, scope) => self.web_links.discard(&server, scope),
            PendingWork::ServerDatabaseForm(server) => {
                if let Some(d) = self.admin.databases(&server) {
                    d.drop_form();
                }
            }
            PendingWork::ServerRemapSuggestions(server, name) => {
                if let Some(d) = self.admin.databases(&server) {
                    d.drop_remap(&name);
                }
            }
            PendingWork::AccessRuleForm(server) => {
                if let Some(a) = self.admin.access(&server) {
                    a.drop_form();
                }
            }
            PendingWork::NewUser(server) => self.admin.drop_new_user(&server),
            PendingWork::PasswordReset(server, _) => self.admin.drop_password_reset(&server),
            // listed last: the Databases are as written by now, but for the
            // removals
            PendingWork::Unwritten => self.give_up_unwritten(),
        }
    }

    fn discard_typed_limit(&mut self, field: FieldId) {
        self.preferences.drop_limit_text(&field);
        self.conflicts.remove(&field);
    }

    /// The Database goes back to what was written. The rows keep their
    /// identity: a write in flight may still be taken back onto them.
    fn revert_row(&mut self, row: DatabaseRowId) {
        let Some(i) = self.databases.iter().position(|d| d.id == row) else {
            return;
        };
        let d = &self.databases[i];
        let Some(applied) = d.applied.clone() else {
            return;
        };
        if !row_unwritten(d) && d.removal.is_none() {
            return;
        }
        let mut roots = self.root_drafts(&applied.roots);
        let d = &mut self.databases[i];
        for (i, root) in roots.iter_mut().enumerate() {
            if let Some(old) = d.roots.iter().find(|r| r.applied_index == Some(i)) {
                root.id = old.id;
            }
        }
        d.state = applied.settings;
        d.roots = roots;
        d.removal = None;
    }

    /// A change that could not be written is given up: the file's content.
    fn give_up_unwritten(&mut self) {
        let removed: Vec<DatabaseRowId> = self
            .databases
            .iter()
            .filter(|d| !d.live())
            .map(|d| d.id)
            .collect();
        for row in removed {
            self.revert_row(row);
        }
        if self.write_error.take().is_some() && self.pending_writes.is_empty() {
            self.unsaved = Default::default();
            if let Ok(doc) = self.disk.parse() {
                let names: Vec<(String, DatabaseRowId)> = self
                    .databases
                    .iter()
                    .filter_map(|d| Some((d.applied.as_ref()?.settings.name.clone(), d.id)))
                    .collect();
                self.databases = self.drafts_for(&doc, &names);
                self.set_applied(doc);
            }
        }
    }

    /// The fields of the Database that hold typed text.
    fn typed_fields(&self, row: DatabaseRowId) -> Vec<FieldId> {
        let Some(d) = self.databases.iter().find(|d| d.id == row) else {
            return Vec::new();
        };
        self.typing
            .keys()
            .filter(|f| match f {
                FieldId::DatabaseName(id) | FieldId::TransformId(id) => *id == d.id,
                FieldId::ScanPath(r) | FieldId::PublishedPath(r) | FieldId::Exclude(r, _) => {
                    d.roots.iter().any(|x| x.id == *r)
                }
                FieldId::HistoryLimit | FieldId::NetworkLimit => false,
            })
            .cloned()
            .collect()
    }
}

/// Whether the row holds something the config does not: a refused or unwritten
/// edit. A Root added and not filled in (and a Database added and left as it
/// was added) is an empty form, not pending.
fn row_unwritten(d: &DatabaseDraft) -> bool {
    let mut now = d.edited();
    let mut kept = d.roots.iter();
    now.roots.retain(|_| {
        kept.next().is_some_and(|r| {
            r.applied_index.is_some()
                || !r.state.scan_path.trim().is_empty()
                || r.state.published_edited
                || !r.state.exclude.is_empty()
                || !r.state.global_exclude
        })
    });
    match &d.applied {
        Some(applied) => now != *applied,
        None => {
            !now.roots.is_empty()
                || !is_default_name(&now.settings.name)
                || !now.settings.transform_id.is_empty()
                || now.settings.transform != TransformPreset::None
                || !now.settings.one_filesystem
        }
    }
}

/// `database`, `database-2`, …: what `add_database` names a new one.
fn is_default_name(name: &str) -> bool {
    match name.strip_prefix("database") {
        Some("") => true,
        Some(rest) => rest
            .strip_prefix('-')
            .is_some_and(|n| n.parse::<u32>().is_ok()),
        None => false,
    }
}
