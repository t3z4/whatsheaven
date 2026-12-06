//! Group membership and permissions state.

use super::*;

/// One resolved group-member row for the profile panel. The
/// address is the participant JID, used only as the target of
/// backend commands; it is never rendered. The label is the
/// person's resolved display name, or a masked identifier when
/// no name is known. The detail is the secondary line: the phone
/// number, present only under a resolved name for a
/// number-addressed participant (a LID-addressed row shows no
/// number, matching how WhatsApp hides it).
#[derive(Clone)]
pub(crate) struct MemberRow {
    pub(crate) address: String,
    pub(crate) label: String,
    pub(crate) detail: Option<String>,
    pub(crate) admin: bool,
    /// The member's own label in this group, shown
    /// as a chip on the row; `None` when they have not set
    /// one.
    pub(crate) member_label: Option<String>,
}

/// One reported message in the admin dock section:
/// the report as the backend answered it, with the archived
/// body filled in when this device holds the message.
#[derive(Clone)]
pub(crate) struct ReportedRow {
    /// The archived message's sender label and body, when
    /// the store holds the message in this group.
    pub(crate) snippet: Option<(String, String)>,
    /// Reporter display labels, resolved on arrival.
    pub(crate) reporters: Vec<String>,
}

/// Group state: member lists, modes and invite data reported by the backend, plus the join-by-link and create-group dialog state.
/// One group's permission settings as last reported by the
/// backend, in the forms the profile panel's switches use.
#[derive(Clone, Copy, Default)]
pub(crate) struct GroupPermissions {
    /// Only admins can add members.
    pub(crate) member_add_admins_only: bool,
    /// Only admins can share the invite link.
    pub(crate) member_link_admins_only: bool,
    /// Frequently-forwarded messages are restricted.
    pub(crate) no_frequently_forwarded: bool,
    /// Members can send messages to the admins for review.
    pub(crate) allow_admin_reports: bool,
    /// Sharing outside the group is limited.
    pub(crate) limit_sharing: bool,
}

pub(crate) struct GroupsState {
    /// Live mode: real group member lists fetched on demand for
    /// the profile panel, labels resolved on arrival (see
    /// `MemberRow`).
    pub(crate) live_members: std::collections::HashMap<u64, Vec<MemberRow>>,
    /// Live mode: whether my own account is an admin of the
    /// group, as the backend computed it from the same group
    /// metadata that produced `live_members`. Gates the
    /// admin-only message actions; absent means unknown, and
    /// unknown never shows an admin action.
    pub(crate) own_admin: std::collections::HashMap<u64, bool>,
    /// Chats whose member list was already requested this panel
    /// session (avoids re-requesting every frame).
    pub(crate) members_requested: std::collections::HashSet<u64>,
    /// The invite link fetched for the group whose dock is open:
    /// (chat id, link). Cleared when the dock switches chats.
    pub(crate) invite_link: Option<(u64, String)>,
    /// The add-participant address awaiting its outcome
    /// (chat id, address as sent): the input keeps the text
    /// until the refreshed member list lands, so a
    /// failed add never eats what the user typed.
    pub(crate) participant_add_awaiting: Option<(u64, String)>,
    /// Per-group membership approval state as last reported by
    /// the backend (chat id -> approval required).
    pub(crate) approval: std::collections::HashMap<u64, bool>,
    /// Per-group (announce, locked) modes as last reported by
    /// the backend.
    pub(crate) modes: std::collections::HashMap<u64, (bool, bool)>,
    /// Per-group permission settings as last reported by the
    /// backend.
    pub(crate) permissions: std::collections::HashMap<u64, GroupPermissions>,
    /// Pending membership requests for the group whose dock is
    /// open: (chat id, (jid, resolved display label) rows). The
    /// JID is the review command's target and is never rendered.
    pub(crate) join_requests: Option<(u64, Vec<(String, String)>)>,
    /// The join-group-by-link dialog state.
    pub(crate) join_link_open: bool,
    pub(crate) join_link_input: String,
    pub(crate) join_link_error: Option<String>,
    /// The invite preview the backend last reported for the
    /// join dialog: the link it was fetched for, the group's
    /// name and its member count. Joining asks for the
    /// preview first, like the official client, and only the
    /// preview's own link can be joined from it.
    pub(crate) join_preview: Option<(String, String, u32)>,
    /// The account's own member label per group, as
    /// the backend last reported it (its own participant row
    /// or a confirmed set). Drives the label editor's draft.
    pub(crate) own_member_labels: std::collections::HashMap<u64, String>,
    /// The member list's search filter and whether its field
    /// is open (the member header's search icon toggles it).
    pub(crate) member_search: String,
    pub(crate) member_search_open: bool,
    /// The member list is expanded past its painted cap (the
    /// "See all" action): a display state, reset per chat.
    pub(crate) members_expanded: bool,
    /// The self row's member-label editor is open.
    pub(crate) member_label_open: bool,
    /// The member-label editor's draft text, and the chat it
    /// was seeded for: switching chats reseeds it from that
    /// group's own label.
    pub(crate) member_label_draft: String,
    pub(crate) member_label_draft_chat: Option<u64>,
    /// A SetOwnMemberLabel command is in flight for this
    /// chat; its outcome event clears the flag and speaks.
    pub(crate) member_label_pending: Option<u64>,
    /// The add-participant "share recent messages" switch:
    /// when on, an add carries the group's recent
    /// eligible history to the new members.
    pub(crate) share_history: bool,
    /// The chat whose last history share failed retryably:
    /// the dock offers the retry while this is set.
    pub(crate) history_retry_chat: Option<u64>,
    /// Reported messages for the group whose dock is open:
    /// (chat id, rows). Admin-only section.
    pub(crate) reported: Option<(u64, Vec<ReportedRow>)>,
    /// Chats whose reported list was already requested this
    /// panel session.
    pub(crate) reported_requested: std::collections::HashSet<u64>,
    /// The reported-list fetch failure for the open dock, in
    /// user words: (chat id, message).
    pub(crate) reported_error: Option<(u64, String)>,
    /// A live CreateGroup command is in flight: set at send,
    /// cleared by the answering group upsert (which speaks the
    /// Info outcome) or by the failure that replaces the Busy
    /// notice.
    pub(crate) create_pending: bool,
    pub(crate) create_error: Option<String>,
    /// Create-group form: the group name.
    pub(crate) create_name: String,
    /// Create-group form: the participants picked on the
    /// participant-picker page, in pick order. The create
    /// sends each one's phone number (the backend also
    /// accepts JIDs); a picked contact with no known number
    /// (demo rosters carry none) sends its display name,
    /// which is all the old free-text field ever carried in
    /// demo mode.
    pub(crate) create_participants: Vec<NewChatContact>,
    /// Create-group form: the participant picker's own
    /// search text (separate from the new-chat picker's, so
    /// the two pages never fight over one buffer).
    pub(crate) create_search: String,
}

/// Which step of the unified new-chat popup is showing: the
/// contact picker (search, the New group and Add contact
/// actions, the self-chat entry, the contact list), the
/// new-contact form the Add contact action opens, the dialpad,
/// or the two pages of the new-group flow the New group action
/// opens (the participant picker, then the group-info page),
/// which live in the panel like every other step so the flow
/// works with no conversation open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NewChatStep {
    /// The contact picker.
    Picker,
    /// The new-contact form.
    ContactForm,
    /// The phone-number dialpad.
    Dialpad,
    /// New group, page one: pick the participants from the
    /// contact list (checkbox rows, search, selected chips).
    GroupParticipants,
    /// New group, page two: the group photo and name, then
    /// create.
    GroupInfo,
    /// The new-contact form's country list: the form's
    /// Country row drills into it, and picking a country (or
    /// going back) returns to the form.
    CountryPicker,
}

/// One row of the new-chat popup's contact list: a person the
/// user can start a chat with, merged from the saved contacts
/// and the roster's existing direct chats. `chat_id` is set
/// when the roster already holds the person's chat (a click
/// selects it directly); otherwise the click resolves the
/// number through the lookup path. `phone` carries the
/// number's digits when known (the search's number match
/// and the lookup input; the row itself shows the name
/// only); it is empty for a roster chat whose address
/// the session has not reported.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NewChatContact {
    /// Display name.
    pub(crate) name: String,
    /// The person's phone number digits, when known.
    pub(crate) phone: String,
    /// The person's @username, when the model carries one.
    /// No source exists in the backend model today: a saved
    /// contact is carried as JID, name and alternate JIDs
    /// only (`backend::SavedContact`), and the session keeps
    /// them as a JID-to-name map, so every constructor leaves
    /// this empty; the picker search matches it whenever a
    /// future source fills it.
    pub(crate) username: String,
    /// The roster chat to select on click, when one exists.
    pub(crate) chat_id: Option<u64>,
    /// The person's own JID (a phone JID or an @lid), when a
    /// source reported one. Group creation addresses a
    /// participant by this when no phone number is known: the
    /// backend parses JIDs, where a display name would fail
    /// the whole create. Empty for a demo roster entry, which
    /// has no address but its name.
    pub(crate) jid: String,
    /// The person's About text, the picker row's second
    /// line (folded to one line; see
    /// `App::ensure_picker_abouts`), when the session's
    /// About cache holds one (the bulk fetch the picker
    /// runs on open). Empty when the cache holds none: the
    /// contact set none, their privacy refuses the lookup,
    /// or the answer has not landed yet.
    pub(crate) about: String,
}
