//! The new-chat popup's state partition (see
//! [`NewChatState`]): the popup that starts a chat, creates
//! a group, and adds a contact.

use super::{Args, NewChatStep};

/// The unified new-chat popup's state: one popup for starting
/// a chat, creating a group, and adding a contact (the flows
/// the chat list used to split across separate dialogs). The
/// three lookup outcomes stay distinct in the state itself: a
/// check in flight, a definitive not-on-WhatsApp answer, and
/// a failed lookup (an error, never reported as not found).
pub(crate) struct NewChatState {
    /// The popup is open.
    pub(crate) open: bool,
    /// The step the popup is showing.
    pub(crate) step: NewChatStep,
    /// The picker step's contact search text.
    pub(crate) search: String,
    /// The phone number as typed (any formatting; the backend
    /// boundary normalizes it). The new-contact form's field,
    /// and the input a picker-row lookup runs for a contact
    /// with no roster chat yet.
    pub(crate) phone: String,
    /// The number whose lookup is in flight, as typed. The
    /// outcome events carry the number back, and only an
    /// outcome for this exact input moves the dialog.
    pub(crate) checking: Option<String>,
    /// The number the server answered is not on WhatsApp.
    pub(crate) not_found: Option<String>,
    /// The lookup failed, in user words, shown inline.
    pub(crate) error: Option<String>,
    /// New-contact form: the contact's first name (the
    /// display name is derived from it).
    pub(crate) first_name: String,
    /// New-contact form: the contact's last name.
    pub(crate) last_name: String,
    /// New-contact form: sync the contact to the phone's own
    /// address book, not only to the WhatsApp contact list
    /// (the form's "Sync contact to phone" switch).
    pub(crate) sync_to_phone: bool,
    /// New-contact form: the ISO code of the country the
    /// form's Country row has selected. Empty until the form
    /// first seeds it from the composed number (see
    /// `form_dirty`); the row falls back to the locale's
    /// country while it is empty.
    pub(crate) form_country_iso: String,
    /// New-contact form: the national number as typed, the
    /// part after the selected country's dial code. The
    /// composed international number is derived from the pair
    /// when the form's Save runs; `phone` stays the composed
    /// number every other step (the dialpad, the lookups)
    /// reads.
    pub(crate) form_phone: String,
    /// New-contact form: the user has edited the form (typed
    /// in the national field or picked a country). Until then
    /// the form re-seeds its country and national split from
    /// `phone` on every frame, so every entry path (the
    /// picker's number handoff, the profile panel, the launch
    /// args) opens the form on the number it was handed.
    pub(crate) form_dirty: bool,
    /// The country list step's search text.
    pub(crate) country_search: String,
    /// The contact save in flight: the number as typed and
    /// the request id the dispatch carried. The save outcome
    /// events carry both back, and only an outcome matching
    /// the pair moves the form (a late answer to an
    /// abandoned save of the same number cannot be mistaken
    /// for the current one).
    pub(crate) saving: Option<(String, u64)>,
    /// The per-session save counter: bumped on every save
    /// dispatch, never reset, so request ids never repeat
    /// within a session.
    pub(crate) save_seq: u64,
    /// The contact save failed, in user words, shown inline
    /// in the form.
    pub(crate) save_error: Option<String>,
    /// The username whose lookup is in flight, as typed.
    /// The outcome events carry the username back, and only
    /// an outcome for this exact input moves the dialog,
    /// the same contract as `checking` for numbers.
    pub(crate) username_checking: Option<String>,
    /// The username the server answered has no account.
    pub(crate) username_not_found: Option<String>,
    /// The username lookup failed, in user words, shown
    /// inline in the picker.
    pub(crate) username_error: Option<String>,
    /// The username exists but its identity is withheld
    /// until the lookup repeats with the account's
    /// username key: the username as typed, kept so the
    /// key retry targets the same account.
    pub(crate) username_key_required: Option<String>,
    /// The username key as typed in the picker, for the
    /// key-required retry.
    pub(crate) username_key: String,
}

impl NewChatState {
    /// The popup's starting state: on the picker step, or
    /// open on the new-contact form when the launch args
    /// asked for that form directly.
    pub(crate) fn new(args: &Args) -> Self {
        Self {
            open: args.new_chat_open || args.new_contact_form,
            step: if args.new_contact_form {
                NewChatStep::ContactForm
            } else {
                NewChatStep::Picker
            },
            search: String::new(),
            phone: String::new(),
            checking: None,
            not_found: None,
            error: None,
            first_name: String::new(),
            last_name: String::new(),
            sync_to_phone: true,
            form_country_iso: String::new(),
            form_phone: String::new(),
            form_dirty: false,
            country_search: String::new(),
            saving: None,
            save_seq: 0,
            save_error: None,
            username_checking: None,
            username_not_found: None,
            username_error: None,
            username_key_required: None,
            username_key: String::new(),
        }
    }

    /// Clears every lookup outcome the popup tracks, for
    /// numbers and usernames alike: a resolved or abandoned
    /// lookup leaves no in-flight input and no stale answer
    /// behind for the next one.
    pub(crate) fn clear_lookup_state(&mut self) {
        self.checking = None;
        self.not_found = None;
        self.error = None;
        self.username_checking = None;
        self.username_not_found = None;
        self.username_error = None;
        self.username_key_required = None;
        self.username_key.clear();
    }
}
