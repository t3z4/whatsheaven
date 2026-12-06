//! Composer drafts, parked composers and the standing notice.

use super::*;

/// A cross-message text selection: the anchor and
/// focus as (message id, character index into the message's
/// painted body text). Either direction is stored as made;
/// stream order normalizes it at highlight and copy time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextSelection {
    pub(crate) anchor: (u64, usize),
    pub(crate) focus: (u64, usize),
}

/// One participant picked from the composer's mention chooser:
/// the participant's JID and the body span the pick inserted
/// (`@<user part>`). A pick attaches at send time only while its
/// span still stands in the draft, so editing the span away (or
/// retyping it by hand) drops the mention, matching native
/// behavior where only a picker choice carries metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MentionPick {
    pub(crate) jid: String,
    pub(crate) span: String,
}

/// The send-relevant composer attachments of one chat, parked
/// while another chat is open: staged files and their caption,
/// the quote and edit targets, and the poll and location drafts.
/// Every one of these is consumed against the open chat at send
/// time, so each belongs to exactly one chat and travels with
/// it, exactly like the parked draft text in
/// [`ComposerState::chat_drafts`].
pub(crate) struct ParkedComposer {
    pub(crate) staged: Vec<StagedMedia>,
    pub(crate) staged_caption: String,
    pub(crate) reply_to: Option<(u64, String, String)>,
    pub(crate) comment_to: Option<(u64, String, String)>,
    pub(crate) editing_id: Option<u64>,
    pub(crate) poll_draft: Option<PollDraft>,
    pub(crate) location_draft: Option<LocationDraft>,
    pub(crate) event_draft: Option<EventDraft>,
    pub(crate) mentions: Vec<MentionPick>,
}

impl ParkedComposer {
    pub(crate) fn is_empty(&self) -> bool {
        self.staged.is_empty()
            && self.staged_caption.is_empty()
            && self.reply_to.is_none()
            && self.comment_to.is_none()
            && self.editing_id.is_none()
            && self.poll_draft.is_none()
            && self.location_draft.is_none()
            && self.event_draft.is_none()
            && self.mentions.is_empty()
    }
}

/// Composer state: the draft and parked per-chat drafts, staged media and captions, the poll and location drafts, quote and edit targets, and the composer's measured stack heights.
pub(crate) struct ComposerState {
    pub(crate) draft: String,
    /// Composer drafts parked per chat: switching chats stores
    /// the current draft here and restores the target chat's, so
    /// a half-typed message survives a detour. The open chat's
    /// draft lives in `draft`; this map holds the parked ones,
    /// and the chat list reads it for its Draft row state.
    pub(crate) chat_drafts: std::collections::HashMap<u64, String>,
    /// Composer attachments parked per chat while another chat
    /// is open (see [`ParkedComposer`]). Switching chats parks
    /// the live attachments here and restores the target chat's,
    /// so staged files, a quote, or an edit target created in
    /// one chat can never be sent into another.
    pub(crate) chat_parked: std::collections::HashMap<u64, ParkedComposer>,
    /// The chat the currently staged files were attached in.
    /// Recorded at stage time and checked again in
    /// `send_staged`: the hard backstop that refuses the send
    /// if the stage ever outlives a switch that did not park it.
    pub(crate) staged_chat: Option<u64>,
    /// Measured height of the floating composer stack (accessory
    /// lines and pill) from the last frame
    /// it was drawn. The conversation reserves exactly this much
    /// bottom clearance, so the clearance cannot desync when the
    /// stack changes shape.
    pub(crate) stack_h: f32,
    /// The composer's "+" rich-message menu is open.
    pub(crate) rich_menu_open: bool,
    /// The poll builder draft, when open.
    pub(crate) poll_draft: Option<PollDraft>,
    /// The event builder draft, when open (attach menu).
    pub(crate) event_draft: Option<EventDraft>,
    /// Files staged in the composer (attach menu), sent together.
    pub(crate) staged: Vec<StagedMedia>,
    /// Caption typed for the staged media (applies to the first
    /// photo of the set, or the document).
    pub(crate) staged_caption: String,
    /// The location form, when open (attach menu).
    pub(crate) location_draft: Option<LocationDraft>,
    /// Quote context for the next sent message: (id, sender, excerpt).
    pub(crate) reply_to: Option<(u64, String, String)>,
    /// Comment context for the next sent message: the
    /// announcement post it comments on, as (id, sender,
    /// excerpt). Armed only in a community announcement group;
    /// a send with this armed goes out as a channel comment on
    /// that post instead of an ordinary chat message.
    pub(crate) comment_to: Option<(u64, String, String)>,
    /// The message currently being edited, if any.
    pub(crate) editing_id: Option<u64>,
    /// Participants picked from the mention chooser for the
    /// draft in `draft` (see [`MentionPick`]). Consumed at send
    /// time against the final body; parked per chat with the
    /// rest of the composer attachments.
    pub(crate) mentions: Vec<MentionPick>,
}

/// What a transient notice is doing, so its banner speaks in
/// the right voice (design standard section 14): an ordinary
/// result in the plain voice, work still in flight with the
/// shared spinner riding in front of its text, and a failure
/// in the danger token like every other failure in the app.
/// A notice is replaced wholesale by the next one, so an
/// in-flight notice never outlives the result that replaces
/// or clears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoticeKind {
    Info,
    Busy,
    Error,
}

/// A transient user-facing notice: its text and its kind.
/// Built through the named constructors so every assignment
/// site declares which voice it means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub text: String,
    pub kind: NoticeKind,
    /// For an Error notice: the underlying source detail, when
    /// the caller has one, carried so the banner's auditable
    /// error report can include it. Never displayed directly.
    pub source: Option<String>,
    /// For an Error notice: where it happened (a surface or
    /// action name), for the same report. Never displayed.
    pub context: Option<String>,
    /// For an Error notice whose display text carries private
    /// content (a user's file name, say): the report-safe form
    /// of the message, built from allowlisted parts only. The
    /// banner's error report uses it instead of the display
    /// text when present, so Copy and Report never carry what
    /// the display text names. Never displayed.
    pub report_text: Option<String>,
}

impl Notice {
    pub(crate) fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind: NoticeKind::Info,
            source: None,
            context: None,
            report_text: None,
        }
    }

    pub(crate) fn busy(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind: NoticeKind::Busy,
            source: None,
            context: None,
            report_text: None,
        }
    }

    pub(crate) fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind: NoticeKind::Error,
            source: None,
            context: None,
            report_text: None,
        }
    }

    /// The message the banner's error report carries for
    /// this notice: the report-safe form when one was set,
    /// the display text otherwise.
    pub(crate) fn report_message(&self) -> &str {
        self.report_text.as_deref().unwrap_or(&self.text)
    }

    /// An Error notice with its source detail and context, for
    /// callers that hold an underlying error worth reporting.
    pub(crate) fn error_detailed(
        text: impl Into<String>,
        source: impl Into<String>,
        context: impl Into<String>,
    ) -> Self {
        Self {
            text: text.into(),
            kind: NoticeKind::Error,
            source: Some(source.into()),
            context: Some(context.into()),
            report_text: None,
        }
    }
}

impl App {
    /// The standing notice's text, if any: the read the banner's
    /// duplicate suppression and the tests need, without
    /// threading the kind through call sites that only care
    /// what the notice says.
    pub(crate) fn notice_str(&self) -> Option<&str> {
        self.shell.notice.as_ref().map(|n| n.text.as_str())
    }

    /// Clears the standing notice when it is a Busy one: the
    /// in-flight marker an async start left behind, whose
    /// completion has now landed without a result notice of
    /// its own. A standing Info or Error notice is a result
    /// and is never cleared by this.
    /// The fixed-vocabulary session summary an auditable error
    /// report carries: mode, connected or not, and sync state,
    /// and nothing else. Built from coarse state only, so it
    /// can never hold an identifier or a name.
    pub(crate) fn error_session_summary(&self) -> core::error_report::SessionSummary {
        if !self.session.live_mode {
            return core::error_report::SessionSummary::demo();
        }
        let (connected, sync) = match &self.session.live {
            Some(s) => {
                let sync = if s.syncing {
                    "syncing"
                } else if s.synced_once {
                    "synced"
                } else {
                    "not synced"
                };
                (s.status.is_linked(), sync)
            }
            None => (false, "not synced"),
        };
        core::error_report::SessionSummary::new("live", connected, sync)
    }

    /// Composes the auditable error report for one failure:
    /// the message as shown, its source detail when known,
    /// where it happened, the app version, the session summary,
    /// and the capture time (all inside the core type).
    pub(crate) fn error_report_for(
        &self,
        message: &str,
        source: Option<&str>,
        context: &str,
    ) -> core::error_report::ErrorReport {
        core::error_report::ErrorReport::capture(
            message,
            source,
            context,
            env!("CARGO_PKG_VERSION"),
            self.error_session_summary(),
        )
    }

    pub(crate) fn clear_busy_notice(&mut self) {
        if self.shell.notice.as_ref().is_some_and(|n| n.kind == NoticeKind::Busy) {
            self.shell.notice = None;
        }
    }
}
