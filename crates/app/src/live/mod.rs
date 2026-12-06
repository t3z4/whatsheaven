//! Live mode: the bridge between the `backend` crate and the UI.
//!
//! In live mode the chat list and conversation are fed by backend
//! events (and, on start, by the `store` archive) instead of the demo
//! dataset. This root holds the shared live types (`LinkStatus`,
//! `MuteChoice`) and the submodule registry; the protocol-shaped
//! helpers live in their own files (JID and identifier mapping in
//! `identity`, timestamps and display times in `timefmt`, model
//! conversion in `convert`). The full map is in MODULES.md, section
//! "Live sub-map".

mod actions;
mod business;
mod changed;
pub(crate) mod comment;
mod events;
mod favorites;
mod media;
mod mentions;
mod messages;
mod profile;
pub(crate) mod readmarks;
#[cfg(test)]
mod replay;
mod restriction;
mod session;
mod zip;

pub(crate) use actions::{dialpad_can_submit, dialpad_press, filter_new_chat_contacts};
pub(crate) use business::{
    format_money, label_color, quick_reply_fragment, quick_reply_matches, quick_reply_matches_for,
    recent_sticker_suppressed,
};
pub(crate) use mentions::{mention_fragment, mention_matches, mention_send_set, mention_span_for, mentions_include};
pub(crate) use restriction::{apply_account_restricted, send_failure_message};
pub(crate) use session::note_window_visibility;
pub(crate) use session::passkey_link::{
    answer_passkey_pin, confirm_passkey_link, poll_passkey_ceremony, settle_passkey_failure,
    start_passkey_ceremony,
};
pub(crate) use zip::{ZipGather, ZipItem, ZipItemState, ZipPayload};

use std::collections::{HashMap, VecDeque};

use crate::state::Notice;

use backend::{
    spawn_backend, Backend, BackendChannels, BackendCommand, BackendConfig, BackendEvent,
    ChatAction, FakeBackend, LiveChat, LiveChatKind, LiveMessage, QrMatrix, QuotedRef, ReceiptKind,
    WhatsappBackend,
};

use core::model::{
    CallDirection, CallEntry, CallKind, Chat, ChatKind, Delivery, Message, MessageKind,
};

use eframe::egui;

mod batch;
mod budget;
mod convert;
mod identity;
mod labels;
mod live_session;
mod live_session_ops;
mod stranded;
mod timefmt;

pub(crate) use batch::{
    chat_sort_cadence, DeferredStoreWrite, EventBatch, EventTallyWrite, FlushStep, HistoryFetch,
    PollTallyWrite,
};
pub(crate) use budget::{
    ByteBudget, MediaThumbKey, AVATAR_BUDGET_BYTES, MEDIA_THUMB_BUDGET_BYTES, MIRROR_PAGE,
    MIRROR_RETENTION_BACKGROUND,
};
pub(crate) use convert::{
    backend_delivery, chat_to_live, event_secret_registration, glanceable_text,
    poll_secret_registration, rsvp_to_backend, to_call_entry, to_chat, to_kind,
    to_message_with_flags, to_rsvp, voice_waveform_bars,
};
pub(crate) use identity::{
    human_error, is_bogus_phone_label, is_bot_chat, is_formatted_phone, is_masked_identifier,
    is_plausible_phone_user, is_raw_identifier, is_server_masked_phone, is_unresolved_identifier,
    jid_id, message_id, STATUS_BROADCAST_JID,
};
pub(crate) use labels::{
    count_reactions, fallback_person_label, jid_user_part, masked_identifier, member_detail,
    next_privacy_audience, privacy_audiences, privacy_value_label, resolve_person_label,
    server_read_receipts,
};
pub(crate) use live_session::{ArchiveLoad, LiveSession, PendingArchiveLoad};
pub(crate) use live_session_ops::ConnectQr;
pub(crate) use stranded::{key_decision, move_stranded_data_aside, stranded_files, KeyDecision};
pub(crate) use timefmt::{
    civil_from_days, day_label_display, fmt_day, fmt_day_canonical, fmt_day_in_zone,
    fmt_event_form_fields, fmt_event_when, fmt_time, fmt_time_in_zone, last_seen_label, local_day,
    local_day_in_zone, local_zone, unix_from_local_wall, unix_from_wall_in_zone,
    utc_offset_in_zone, MONTH_NAMES,
};

/// The mute duration choices (design standard section 24), matching the durations WhatsApp itself presents. The header overflow menu no longer offers them (the native menu carries no mute rows; mute lives in the info
/// panels), so the timed-mute entry point has no UI caller today: it stays for the mute tests and the info-panel work that owns the duration choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum MuteChoice {
    /// Mute for 8 hours.
    Hours8,
    /// Mute for 1 week.
    Week,
    /// Mute with no end.
    Always,
}

/// The current time as unix seconds (0 if the clock is somehow
/// before the epoch).
pub(crate) fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Where the link flow currently stands (drives the connect screen's
/// status line and the account modal).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LinkStatus {
    /// Backend started, nothing heard yet.
    Starting,
    /// A QR payload is on screen, waiting for a scan.
    WaitingQr,
    /// A pairing code is on screen.
    CodeReady,
    /// The server gated the link behind a passkey check; the
    /// assertion step is outstanding.
    PasskeyRequired,
    /// The passkey link is at the verification stage; the user
    /// must confirm the code before the link completes.
    PasskeyConfirm,
    /// Linked and connected.
    Linked,
    /// A log out was confirmed here and the disconnect command
    /// is in flight; the session ends when the backend reports
    /// it (or its channel closes).
    LoggingOut,
    /// Logged out (phone or server side).
    LoggedOut,
    /// Temporarily banned by the server.
    Banned(u32),
    /// Connection lost; the backend reconnects on its own.
    Lost(String),
    /// The worker crashed (the supervisor restarted it when possible).
    Crashed(String),
    /// A persistent failure state.
    Failed(String),
}

impl LinkStatus {
    /// Short status line for the connect screen.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Starting => crate::i18n::t("connect.status_connecting"),
            Self::WaitingQr => crate::i18n::t("connect.status_waiting_scan"),
            Self::CodeReady => crate::i18n::t("connect.status_code_ready"),
            Self::PasskeyRequired => crate::i18n::t("connect.status_passkey_required"),
            Self::PasskeyConfirm => crate::i18n::t("connect.status_passkey_confirm"),
            Self::Linked => crate::i18n::t("connect.status_linked"),
            Self::LoggingOut => crate::i18n::t("connect.status_logging_out"),
            Self::LoggedOut => crate::i18n::t("connect.status_logged_out"),
            Self::Banned(code) => {
                crate::i18n::tf("connect.status_banned", "code", &code.to_string())
            }
            Self::Lost(reason) => reason.clone(),
            Self::Crashed(summary) => crate::i18n::tf("connect.status_crashed", "summary", summary),
            Self::Failed(message) => message.clone(),
        }
    }

    pub(crate) fn is_linked(&self) -> bool {
        matches!(self, Self::Linked)
    }
}

/// How long a pairing code stays valid. The library does not carry
/// the expiry across the backend boundary yet, so the app tracks it
/// from receipt; WhatsApp codes live for roughly three minutes.
pub(crate) const PAIR_CODE_TTL: std::time::Duration = std::time::Duration::from_secs(180);

/// Per-frame budget for applying backend events. A first link or a reconnect can queue thousands of upserts at once; applying all
/// of them in one frame froze the UI for seconds to minutes. One batch applies at most this much wall time (and never more than
/// [`MAX_EVENTS_PER_FRAME`] events), then the rest of the queue waits for the next frame, which `poll_backend` requests itself
/// while a backlog remains.
const EVENT_FRAME_BUDGET: std::time::Duration = std::time::Duration::from_millis(8);

/// Hard cap on events applied in one frame, whatever the clock
/// says: the wall-time budget alone would let a burst of trivial
/// events (typing, receipts) run far past a frame's share.
const MAX_EVENTS_PER_FRAME: usize = 256;

/// During an active sync episode the deferred chat-list sort runs at most once per this many batch flushes: a
/// first link files thousands of upserts, and sorting the whole list after every 256-event batch made the flush itself the
/// frame cost. The order between sorts may lag, never the final order: a sort is forced when the episode completes, and
/// outside a sync episode every flush sorts as before.
pub(crate) const SYNC_SORT_FLUSH_INTERVAL: u32 = 16;

#[cfg(test)]
mod time_format_tests {
    use super::{
        fmt_day_in_zone, fmt_time_in_zone, local_day_in_zone, unix_from_wall_in_zone,
        utc_offset_in_zone,
    };

    fn zone(name: &str) -> Option<tz::TimeZoneRef<'static>> {
        tzdb::tz_by_name(name)
    }

    /// The reported case: a message the phone shows at
    /// 15:28 in Makassar (UTC+8) read 08:28 here, because
    /// the clock ran on the UTC grid.
    #[test]
    fn fmt_time_renders_the_local_wall_clock() {
        // 2026-11-30 08:28:00 UTC.
        let ts = 1_796_027_280;
        assert_eq!(fmt_time_in_zone(ts, zone("Asia/Makassar")), "16:28");
        assert_eq!(fmt_time_in_zone(ts, zone("UTC")), "08:28");
    }

    /// Zones with DST move with the season: the same UTC
    /// noon is 07:00 in a New York winter and 08:00 in
    /// summer.
    #[test]
    fn fmt_time_follows_dst() {
        // 2026-01-15 and 2026-07-15, both 12:00:00 UTC.
        assert_eq!(fmt_time_in_zone(1_768_478_400, zone("America/New_York")), "07:00");
        assert_eq!(fmt_time_in_zone(1_784_116_800, zone("America/New_York")), "08:00");
        assert_eq!(utc_offset_in_zone(1_768_478_400, zone("America/New_York")), -18_000);
        assert_eq!(utc_offset_in_zone(1_784_116_800, zone("America/New_York")), -14_400);
    }

    /// A message at 00:30 local belongs to the new local
    /// day even though UTC still calls it the day before:
    /// its separator must read Today, not a stale date.
    #[test]
    fn fmt_day_uses_the_local_day_boundary() {
        // 2026-11-30 17:30 UTC is 2026-12-01 00:30 in
        // Makassar; "now" is 2026-12-01 04:00 UTC, noon
        // the same local day.
        let ts = 1_796_059_800;
        let now = 1_796_097_600;
        assert_eq!(local_day_in_zone(ts, zone("Asia/Makassar")), 20_788);
        assert_eq!(fmt_day_in_zone(ts, now, zone("Asia/Makassar")), "Today");
        assert_eq!(fmt_day_in_zone(ts, now, zone("UTC")), "Yesterday");
    }

    /// A wall reading in the spring-forward gap does
    /// not exist; it resolves forward out of the gap,
    /// so 02:30 on 2026-03-08 in New York lands on the
    /// instant that displays as 03:30, not 01:30.
    #[test]
    fn wall_times_in_the_dst_gap_shift_forward() {
        // 2026-03-08 02:30 encoded as if UTC.
        let wall = 1_772_937_000;
        let ts = unix_from_wall_in_zone(wall, zone("America/New_York"));
        assert_eq!(ts, 1_772_955_000);
        assert_eq!(fmt_time_in_zone(ts, zone("America/New_York")), "03:30");
    }

    /// A wall reading in the fall-back hour names two
    /// instants; the conversion takes the first, and a
    /// plain reading elsewhere round-trips exactly.
    #[test]
    fn wall_times_in_the_dst_fold_take_the_first_occurrence() {
        // 2026-11-01 01:30 encoded as if UTC.
        let wall = 1_793_496_600;
        let ts = unix_from_wall_in_zone(wall, zone("America/New_York"));
        assert_eq!(ts, 1_793_511_000);
        assert_eq!(utc_offset_in_zone(ts, zone("America/New_York")), -14_400);
        assert_eq!(fmt_time_in_zone(ts, zone("America/New_York")), "01:30");
        // 2026-11-30 16:28 in Makassar is 08:28 UTC.
        assert_eq!(unix_from_wall_in_zone(1_796_056_080, zone("Asia/Makassar")), 1_796_027_280);
    }
}

#[cfg(test)]
mod bot_chat_flag_tests {
    use super::*;

    fn live_chat(jid: &str, title: &str) -> LiveChat {
        LiveChat {
            jid: jid.to_owned(),
            kind: backend::LiveChatKind::Dm,
            title: title.to_owned(),
            preview: String::new(),
            preview_sender: None,
            timestamp: 1_796_000_000,
            unread: 0,
            unread_reported: false,
            pinned: false,
            archived: false,
            locked: false,
            muted: false,
            mute_until: 0,
            parent_jid: None,
            is_parent: false,
            from_history: false,
            ephemeral_secs: 0,
        }
    }

    /// The Meta AI flag comes from the address, not the name:
    /// a bot-server chat flags (and badges verified) whatever
    /// its title says, and a contact merely NAMED "Meta AI" on
    /// a person address never flags.
    #[test]
    fn bot_flagging_keys_on_the_bot_server_address() {
        let bot = to_chat(&live_chat("867051314767696@bot", "Meta AI"));
        assert!(bot.meta_ai);
        assert!(bot.verified);
        let bot_renamed = to_chat(&live_chat("867051314767696@bot", "Assistant"));
        assert!(bot_renamed.meta_ai);
        let lookalike = to_chat(&live_chat("10000000001@s.whatsapp.net", "Meta AI"));
        assert!(!lookalike.meta_ai);
        assert!(!lookalike.verified);
    }

    /// The assistant's legacy phone-number address flags the
    /// same way: a conversation created before the bot JID
    /// migration lives under 13135550002@s.whatsapp.net, and
    /// native clients treat that number and the bot address
    /// as the same contact. A neighboring number never flags:
    /// the special case is the one service address.
    #[test]
    fn the_classic_meta_ai_address_flags_as_meta_ai() {
        let classic = to_chat(&live_chat("13135550002@s.whatsapp.net", "Meta AI"));
        assert!(classic.meta_ai);
        assert!(classic.verified);
        let neighbor = to_chat(&live_chat("13135550003@s.whatsapp.net", "Meta AI"));
        assert!(!neighbor.meta_ai);
        assert!(!neighbor.verified);
    }
}

/// Which fetch rail one ZIP export attachment rides:
/// the same fetch the message's own display or
/// download uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZipKind {
    /// FetchPhoto, answered with photo bytes.
    Photo,
    /// FetchVideo, answered with a cache file path.
    Video,
    /// FetchVoice, answered with voice bytes.
    Voice,
    /// DownloadMedia, answered with a saved file path.
    Document,
    /// FetchSticker, answered with sticker bytes.
    Sticker,
}

#[cfg(test)]
mod link_status_label_tests {
    use super::LinkStatus;

    #[test]
    fn status_labels_never_narrate_the_machinery() {
        // The connect screen's status line is user guidance, not
        // a log: no label may name the connection worker or any
        // other implementation part.
        let statuses = [
            LinkStatus::Starting,
            LinkStatus::WaitingQr,
            LinkStatus::CodeReady,
            LinkStatus::Linked,
            LinkStatus::LoggingOut,
            LinkStatus::LoggedOut,
            LinkStatus::Banned(401),
            LinkStatus::Lost("Connection lost.".to_owned()),
            LinkStatus::Crashed("summary".to_owned()),
            LinkStatus::Failed("message".to_owned()),
        ];
        for status in statuses {
            let label = status.label();
            assert!(!label.to_lowercase().contains("worker"), "label: {label}");
        }
        assert_eq!(LinkStatus::Starting.label(), "Connecting…");
    }
}

#[cfg(test)]
mod send_failure_text_tests {
    use super::restriction::send_failure_key;
    use backend::{SendFailureKind, SendFailureStage};

    /// Each failure kind selects its own locale key, and the
    /// stage never changes the selection: the wording must not
    /// pretend to a diagnosis the stage cannot support.
    #[test]
    fn kind_selects_the_key_and_stage_never_does() {
        let stages = [
            SendFailureStage::PrepLid,
            SendFailureStage::PrepDevices,
            SendFailureStage::PrepGroup,
            SendFailureStage::Write,
            SendFailureStage::Other,
        ];
        let kinds = [
            (SendFailureKind::Timeout, "notice.send_failed_timeout"),
            (SendFailureKind::Offline, "notice.send_failed_offline"),
            (SendFailureKind::Rejected, "notice.send_failed_rejected"),
            (SendFailureKind::Other, "notice.send_failed_generic"),
        ];
        for (kind, key) in kinds {
            assert_eq!(send_failure_key(kind), key);
            // The key function takes the kind alone, so stages
            // cannot leak into the selection; this loop pins
            // that every stage exists beside every kind without
            // a second wording anywhere.
            for stage in stages {
                let _ = backend::SendFailure { kind, stage };
            }
        }
    }

    /// The selected keys resolve to real locale text in the
    /// source locale, not to the key itself (the i18n fallback
    /// for a missing key).
    #[test]
    fn selected_keys_resolve_to_locale_text() {
        for kind in [
            SendFailureKind::Timeout,
            SendFailureKind::Offline,
            SendFailureKind::Rejected,
            SendFailureKind::Other,
        ] {
            let key = send_failure_key(kind);
            let text = crate::i18n::t(key);
            assert_ne!(text, key, "key {key} must exist in the locale files");
            assert!(!text.is_empty(), "key {key} must not resolve to an empty string");
        }
    }
}

#[cfg(test)]
mod day_label_tests {
    use super::{civil_from_days, day_label_display, fmt_day, fmt_day_canonical};

    #[test]
    fn civil_dates_convert_on_known_days() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29), "leap day");
        assert_eq!(civil_from_days(20_771), (2026, 11, 14));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    /// The stored-label contract: the canonical form keeps
    /// the English tokens the sort and parse code matches,
    /// and the display form paints exactly what fmt_day says
    /// (in tests the active locale is English, so display is
    /// identity there; a localized build re-renders the
    /// words and month names through the locale).
    #[test]
    fn canonical_labels_ignore_locale_and_display_matches_fmt_day() {
        let now = crate::state::now_unix() as i64;
        let older = 20_771 * 86_400 + 3_600; // 14 November 2026, 01:00 UTC
        let canon_today = fmt_day_canonical(now);
        let canon_yesterday = fmt_day_canonical(now - 86_400);
        let canon_older = fmt_day_canonical(older);
        let disp_today = day_label_display("Today");
        let disp_yesterday = day_label_display("Yesterday");
        let disp_march = day_label_display("3 March 2026");
        let shown_older = fmt_day(older);
        assert_eq!(canon_today, "Today", "stored labels stay canonical");
        assert_eq!(canon_yesterday, "Yesterday", "stored labels stay canonical");
        // The fixed instant's local date depends on the device
        // zone (01:00 UTC is still the 13th in the Americas),
        // so the expectation comes from the same local grid
        // instead of a hardcoded UTC date: the canonical label
        // for an older day is exactly what fmt_day renders,
        // and its display form paints that label unchanged.
        assert_eq!(canon_older, shown_older, "canonical and fmt_day share the local grid");
        assert_eq!(
            day_label_display(&canon_older),
            shown_older,
            "a stored date paints as fmt_day renders it"
        );
        assert_eq!(disp_today, "Today");
        assert_eq!(disp_yesterday, "Yesterday");
        assert_eq!(
            day_label_display("14 November 2026"),
            "14 November 2026",
            "display is identity"
        );
        assert_eq!(disp_march, "3 March 2026");
        assert_eq!(day_label_display("3 March 2026"), "3 March 2026", "display is identity");
    }
}

#[cfg(test)]
mod key_decision_tests {
    use super::*;

    fn unreadable_key() -> store::StoreError {
        store::StoreError::Io(std::io::Error::other(
            "the database key could not be read from the system keyring: locked",
        ))
    }

    /// a real start whose key cannot be loaded
    /// must abort with the reason surfaced, never run under a
    /// substitute key.
    #[test]
    fn key_load_error_aborts_a_real_start() {
        match key_decision(&Err(unreadable_key()), false) {
            KeyDecision::Abort(message) => {
                assert!(message.contains("could not be read"), "{message}");
                assert!(message.contains("did not connect"), "{message}");
            }
            KeyDecision::Run(_) => {
                panic!("a failed key load must not produce a key for a real start")
            }
        }
    }

    #[test]
    fn loaded_key_passes_through_in_both_modes() {
        let key = [7u8; 32];
        for fake in [false, true] {
            match key_decision(&Ok(key), fake) {
                KeyDecision::Run(k) => assert_eq!(k, key),
                KeyDecision::Abort(m) => panic!("a loaded key must start, got abort: {m}"),
            }
        }
    }

    /// Demo mode is exempt: the fake backend never opens a
    /// database, so a key load error must not block it.
    #[test]
    fn demo_start_proceeds_despite_a_key_load_error() {
        assert!(matches!(key_decision(&Err(unreadable_key()), true), KeyDecision::Run(_)));
    }
}

#[cfg(test)]
mod chat_sort_cadence_tests {
    use super::{chat_sort_cadence, SYNC_SORT_FLUSH_INTERVAL};

    /// Outside a sync episode every flush sorts, exactly
    /// as the flush always did, and the counter stays reset.
    #[test]
    fn no_sync_sorts_every_flush() {
        assert_eq!(chat_sort_cadence(false, false, 0), (true, 0));
        assert_eq!(chat_sort_cadence(false, false, 7), (true, 0));
    }

    /// A forced sort (a sync completion) sorts at any
    /// counter value and resets the cadence.
    #[test]
    fn forced_sort_always_runs_and_resets() {
        assert_eq!(chat_sort_cadence(true, true, 0), (true, 0));
        assert_eq!(chat_sort_cadence(true, true, 3), (true, 0));
    }

    /// Inside an episode the sort runs once per
    /// interval of flushes, never more often, and the counter
    /// cycles back to zero when it runs.
    #[test]
    fn sync_episode_sorts_once_per_interval() {
        let mut counter = 0;
        let mut sorts = 0;
        for _ in 0..(SYNC_SORT_FLUSH_INTERVAL * 2) {
            let (sort, next) = chat_sort_cadence(true, false, counter);
            if sort {
                sorts += 1;
                assert_eq!(next, 0, "a run sort resets the counter");
            }
            counter = next;
        }
        assert_eq!(sorts, 2, "one sort per interval of flushes");
        assert_eq!(counter, 0);
    }
}

#[cfg(test)]
mod byte_budget_tests {
    use super::{ByteBudget, MediaThumbKey};
    use std::collections::HashMap;

    /// Inserts into a plain map under a 100-byte tracker,
    /// evicting oldest first exactly as the `LiveSession`
    /// helpers do, so the accounting contract is tested without
    /// building a whole session.
    fn put<const LIMIT: usize>(
        map: &mut HashMap<u64, Vec<u8>>,
        budget: &mut ByteBudget<u64, LIMIT>,
        id: u64,
        bytes: Vec<u8>,
    ) {
        let new_bytes = bytes.len();
        let replaced = map.insert(id, bytes).map(|old| old.len());
        budget.track_insert(id, replaced, new_bytes);
        while budget.over_budget() {
            let Some(oldest) = budget.oldest() else { break };
            let removed = map.remove(&oldest).map_or(0, |old| old.len());
            budget.track_eviction(removed);
        }
    }

    #[test]
    fn over_budget_eviction_drops_oldest_first_and_totals_stay_correct() {
        let mut map = HashMap::new();
        let mut budget = ByteBudget::<u64, 100>::new();
        put(&mut map, &mut budget, 1, vec![0; 40]);
        put(&mut map, &mut budget, 2, vec![0; 40]);
        assert_eq!(budget.total_bytes, 80);
        // The third insert crosses the budget: the oldest entry
        // goes, the two newest stay, and the total is the sum of
        // what the map actually holds.
        put(&mut map, &mut budget, 3, vec![0; 40]);
        assert!(!map.contains_key(&1), "the oldest entry is evicted");
        assert!(map.contains_key(&2) && map.contains_key(&3));
        assert_eq!(budget.total_bytes, 80);
        assert_eq!(budget.total_bytes, map.values().map(Vec::len).sum::<usize>());
    }

    #[test]
    fn replace_refreshes_position_and_does_not_double_count() {
        let mut map = HashMap::new();
        let mut budget = ByteBudget::<u64, 100>::new();
        put(&mut map, &mut budget, 1, vec![0; 60]);
        put(&mut map, &mut budget, 2, vec![0; 30]);
        // Replacing key 1 swaps its bytes (60 out, 50 in) and
        // makes it the freshest entry, so key 2 is now oldest.
        put(&mut map, &mut budget, 1, vec![0; 50]);
        assert_eq!(budget.total_bytes, 80, "replaced bytes count once");
        assert_eq!(budget.oldest(), Some(2));
        put(&mut map, &mut budget, 3, vec![0; 30]);
        assert!(!map.contains_key(&2), "the refreshed key outlives the older one");
        assert!(map.contains_key(&1) && map.contains_key(&3));
        assert_eq!(budget.total_bytes, 80);
    }

    #[test]
    fn remove_drops_accounting() {
        let mut map = HashMap::new();
        let mut budget = ByteBudget::<u64, 100>::new();
        put(&mut map, &mut budget, 1, vec![0; 40]);
        put(&mut map, &mut budget, 2, vec![0; 40]);
        if let Some(old) = map.remove(&1) {
            budget.track_remove(&1, old.len());
        }
        assert_eq!(budget.total_bytes, 40);
        assert_eq!(budget.oldest(), Some(2), "the removed key leaves the eviction order");
        // A remove for an absent key changes nothing.
        if let Some(old) = map.remove(&99) {
            budget.track_remove(&99, old.len());
        }
        assert_eq!(budget.total_bytes, 40);
    }

    #[test]
    fn an_entry_larger_than_the_budget_evicts_itself() {
        let mut map = HashMap::new();
        let mut budget = ByteBudget::<u64, 100>::new();
        put(&mut map, &mut budget, 1, vec![0; 150]);
        assert!(map.is_empty(), "an oversized entry is never cached");
        assert_eq!(budget.total_bytes, 0);
        assert!(!budget.over_budget());
    }

    #[test]
    fn the_combined_media_order_spans_both_maps() {
        // The media budget is shared: a video insert can evict a
        // photo, because eviction follows the one insertion
        // order across both maps.
        let mut photos: HashMap<u64, Vec<u8>> = HashMap::new();
        let mut videos: HashMap<u64, Vec<u8>> = HashMap::new();
        let mut budget = ByteBudget::<MediaThumbKey, 100>::new();
        let mut put_both =
            |budget: &mut ByteBudget<MediaThumbKey, 100>, key: MediaThumbKey, bytes: Vec<u8>| {
                let new_bytes = bytes.len();
                let replaced = match key {
                    MediaThumbKey::Photo(id) => photos.insert(id, bytes),
                    MediaThumbKey::Video(id) => videos.insert(id, bytes),
                }
                .map(|old| old.len());
                budget.track_insert(key, replaced, new_bytes);
                while budget.over_budget() {
                    let Some(oldest) = budget.oldest() else { break };
                    let removed = match oldest {
                        MediaThumbKey::Photo(id) => photos.remove(&id),
                        MediaThumbKey::Video(id) => videos.remove(&id),
                    }
                    .map_or(0, |old| old.len());
                    budget.track_eviction(removed);
                }
            };
        put_both(&mut budget, MediaThumbKey::Photo(1), vec![0; 60]);
        put_both(&mut budget, MediaThumbKey::Video(2), vec![0; 60]);
        assert!(photos.is_empty(), "the older photo is evicted by the video insert");
        assert_eq!(videos.len(), 1);
        assert_eq!(budget.total_bytes, 60);
    }
}
