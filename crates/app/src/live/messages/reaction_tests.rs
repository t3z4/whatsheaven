//! Reaction tests: reaction application in the message mirror.

use super::*;
use crate::state::{App, Args};

const GROUP_JID: &str = "120363001234567890@g.us";
const DM_JID: &str = "6281234567890@s.whatsapp.net";
const ALICE_JID: &str = "6281111111111@s.whatsapp.net";

/// An app in live mode on a hand-fed backend channel, the
/// same harness shape as the other live test modules.
pub(super) fn live_app() -> (
    App,
    std::sync::mpsc::Sender<BackendEvent>,
    egui::Context,
    std::sync::mpsc::Receiver<BackendCommand>,
) {
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx);
    let mut app = App::new(Args::parse(), &ctx);
    // App::new starts a real live session against this
    // machine's data dir (Args defaults to live), and that
    // start kicks off the deferred archive load on a worker
    // thread. The harness installs its own session below, so
    // the startup session is dropped first and the load is
    // settled here, while it can only land on no session and
    // be discarded: keyed on the load's own completion state
    // (the pending load clearing), never a frame count. After
    // this the load can never land mid-test and swap the
    // harness session's store, chat list and mirror for the
    // machine archive's contents, whatever the timing.
    app.session.live = None;
    app.session.archive_reopen = None;
    for _ in 0..30_000 {
        if app.session.archive_load.is_none() {
            break;
        }
        app.poll_archive_load();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(app.session.archive_load.is_none(), "the startup archive load did not settle");
    app.session.live_start_error = None;
    app.session.logged_out = false;
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<BackendCommand>();
    let (evt_tx, evt_rx) = std::sync::mpsc::channel::<BackendEvent>();
    app.session.live = Some(LiveSession {
        saved_contacts: std::collections::HashMap::new(),
        saved_contact_forms: std::collections::HashMap::new(),
        retired_contact_forms: std::collections::HashMap::new(),
        saved_contacts_report_step: 0,
        orphaned_contact_forms: std::collections::HashSet::new(),
        sync_finishing: false,
        chat_positions: std::collections::HashMap::new(),
        roster_generation: 0,
        archive_starred_generation: 0,
        pending_archive: None,
        channels: BackendChannels { commands: cmd_tx, events: evt_rx },
        status: LinkStatus::Linked,
        qr: None,
        qr_expires_at: None,
        pair_code: None,
        pair_code_at: None,
        passkey: None,
        passkey_ceremony: Default::default(),
        account: "Test account".to_owned(),
        meta_ai_jid: None,
        connected_at: None,
        syncing: false,
        sync_last_activity: None,
        synced_once: false,
        sync_percent: None,
        sync_completed_at: None,
        seeded_unread: std::collections::HashSet::new(),
        msg_index: HashMap::new(),
        msg_index_complete: std::collections::HashSet::new(),
        ephemeral_index: std::collections::BTreeMap::new(),
        store: Some(store::Store::open_in_memory().unwrap()),
        jids: HashMap::new(),
        messages: HashMap::new(),
        times: HashMap::new(),
        fake: true,
        logout_requested: false,
        app_state_resyncing: false,
        flags: HashMap::new(),
        engaged_chats: std::collections::HashSet::new(),
        poll_ballots: HashMap::new(),
        event_ballots: HashMap::new(),
        photo_refs: HashMap::new(),
        voice_refs: HashMap::new(),
        video_refs: HashMap::new(),
        video_thumbs: HashMap::new(),
        poster_refs: HashMap::new(),
        video_dims: HashMap::new(),
        document_refs: HashMap::new(),
        gif_videos: std::collections::HashSet::new(),
        sticker_anim: HashMap::new(),
        sticker_thumbs: HashMap::new(),
        document_thumbs: HashMap::new(),
        location_thumbs: HashMap::new(),
        preview_thumbs: HashMap::new(),
        view_once_ids: std::collections::HashSet::new(),
        verified_names: HashMap::new(),
        verified_levels: HashMap::new(),
        verified_checked: std::collections::HashSet::new(),
        sticker_refs: HashMap::new(),
        photo_thumbs: HashMap::new(),
        message_mentions: HashMap::new(),
        names: HashMap::new(),
        avatar_bytes: HashMap::new(),
        media_thumb_budget: crate::live::ByteBudget::default(),
        avatar_byte_budget: crate::live::ByteBudget::default(),
        avatar_missing: HashMap::new(),
        avatar_requested: std::collections::HashSet::new(),
        history: HashMap::new(),
        history_boundary: std::collections::HashSet::new(),
        channel_meta: HashMap::new(),
        channel_infos: HashMap::new(),
        server_ids: HashMap::new(),
        channel_history: HashMap::new(),
        pending_channel_votes: HashMap::new(),
        channels_list_requested: false,
        channel_directory: Vec::new(),
        channel_directory_requested: false,
        channel_info_requested: std::collections::HashSet::new(),
        history_armed: std::collections::HashSet::new(),
        paged_chats: std::collections::HashSet::new(),
        paged_to_start: std::collections::HashSet::new(),
    });
    app.session.live_mode = true;
    (app, evt_tx, ctx, cmd_rx)
}

pub(super) fn drain_all(app: &mut App, ctx: &egui::Context) {
    for _ in 0..512 {
        app.poll_backend(ctx);
        // Quiescent also requires no deferred archive load in
        // flight or staging: its landing swaps the session's
        // store and chat list and seeds the mirror, so a drain
        // that returned earlier would let assertions race it.
        if app.session.archive_load.is_none()
            && app.session.live.as_ref().is_none_or(|s| s.pending_archive.is_none())
            && app.session.event_queue.is_empty()
            && !app.session.event_batch.flush_pending
        {
            return;
        }
        // Yield between polls: the deferred archive load
        // settles on a worker thread, and a tight spin can
        // starve it past the iteration cap on a slow or
        // throttled machine.
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the event queue did not drain");
}

pub(super) fn sent_commands(
    cmd_rx: &std::sync::mpsc::Receiver<BackendCommand>,
) -> Vec<BackendCommand> {
    let mut out = Vec::new();
    while let Ok(cmd) = cmd_rx.try_recv() {
        out.push(cmd);
    }
    out
}

/// Feeds one message into the live mirror and opens its
/// chat, returning the app message ID.
pub(super) fn open_message(
    app: &mut App,
    tx: &std::sync::mpsc::Sender<BackendEvent>,
    ctx: &egui::Context,
    msg: LiveMessage,
) -> u64 {
    let chat_jid = msg.chat_jid.clone();
    let proto = msg.id.clone();
    tx.send(BackendEvent::MessageUpsert(msg)).unwrap();
    drain_all(app, ctx);
    app.chatlist.selected_chat = jid_id(&chat_jid);
    app.sync_conversation();
    message_id(&chat_jid, &proto)
}

pub(super) fn alice_group_message() -> LiveMessage {
    let mut msg = LiveMessage::text(
        "g1",
        GROUP_JID,
        Some("Alice".to_owned()),
        "hello group",
        1_700_000_000,
        false,
    );
    msg.sender_jid = Some(ALICE_JID.to_owned());
    msg
}

pub(super) fn mirror_reactions(app: &App, chat_id: u64, mid: u64) -> Vec<(String, u32)> {
    let mirror = app.session.live.as_ref().unwrap().messages.get(&chat_id).unwrap();
    mirror.iter().find(|(_, m)| m.id == mid).unwrap().1.reactions.clone()
}

pub(super) fn react_command(
    cmd_rx: &std::sync::mpsc::Receiver<BackendCommand>,
) -> (String, String, Option<String>, bool, String) {
    let sent = sent_commands(cmd_rx);
    let found = sent.iter().find_map(|c| match c {
        BackendCommand::React { chat_jid, message_id, sender_jid, from_me, emoji } => Some((
            chat_jid.clone(),
            message_id.clone(),
            sender_jid.clone(),
            *from_me,
            emoji.clone(),
        )),
        _ => None,
    });
    found.expect("a reaction command is sent")
}

/// A group reaction names the participant who authored the
/// target message: the JID recorded for the message when it
/// arrived is what the command carries, not None.
#[test]
pub(super) fn group_reaction_names_the_message_author() {
    let (mut app, tx, ctx, cmd_rx) = live_app();
    let mid = open_message(&mut app, &tx, &ctx, alice_group_message());
    app.apply_reaction(mid, "👍");
    let (chat_jid, message_id, sender_jid, from_me, emoji) = react_command(&cmd_rx);
    assert_eq!(chat_jid, GROUP_JID);
    assert_eq!(message_id, "g1");
    assert_eq!(sender_jid.as_deref(), Some(ALICE_JID), "the author is named");
    assert!(!from_me);
    assert_eq!(emoji, "👍");
}

/// A history-sync redelivery of a message that already
/// carries reactions must not erase them: a message payload
/// never carries the reactions (they arrive as their own
/// updates), so the redelivered copy's empty reaction list
/// is silence, not a removal. The mirror and the archive
/// both keep the counts the reaction updates established.
#[test]
pub(super) fn sync_redelivery_keeps_reactions() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let mid = open_message(&mut app, &tx, &ctx, alice_group_message());
    let chat_id = jid_id(GROUP_JID);
    tx.send(BackendEvent::ReactionUpdate {
        chat_jid: GROUP_JID.to_owned(),
        message_id: "g1".to_owned(),
        actor: "Alice".to_owned(),
        emoji: "👍".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(mirror_reactions(&app, chat_id, mid), vec![("👍".to_owned(), 1)]);
    let mut again = alice_group_message();
    again.from_history = true;
    tx.send(BackendEvent::MessageUpsert(again)).unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(
        mirror_reactions(&app, chat_id, mid),
        vec![("👍".to_owned(), 1)],
        "the mirror keeps the reactions across a sync redelivery"
    );
    let stored =
        app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(GROUP_JID).unwrap();
    let row = stored.iter().find(|(m, _)| m.id == "g1").expect("the message is archived");
    assert_eq!(
        row.0.reactions,
        vec![("👍".to_owned(), 1)],
        "the archive keeps the reactions across a sync redelivery"
    );
}

/// Reacting to my own group message needs no sender: the
/// library resolves my group identity itself, and a sender
/// in my name could even be the wrong one (PN vs LID
/// addressing is the library's call).
#[test]
pub(super) fn own_group_reaction_omits_the_sender() {
    let (mut app, tx, ctx, cmd_rx) = live_app();
    let msg = LiveMessage::text("g2", GROUP_JID, None, "my own", 1_700_000_000, true);
    let mid = open_message(&mut app, &tx, &ctx, msg);
    app.apply_reaction(mid, "👍");
    let (_, _, sender_jid, from_me, _) = react_command(&cmd_rx);
    assert_eq!(sender_jid, None);
    assert!(from_me);
}

/// Direct-chat reactions are unchanged: no sender is
/// attached even though the partner's JID is on record,
/// because a DM key carries no participant.
#[test]
pub(super) fn dm_reaction_carries_no_sender() {
    let (mut app, tx, ctx, cmd_rx) = live_app();
    let mut msg =
        LiveMessage::text("d1", DM_JID, Some("Partner".to_owned()), "hi", 1_700_000_000, false);
    msg.sender_jid = Some(DM_JID.to_owned());
    let mid = open_message(&mut app, &tx, &ctx, msg);
    app.apply_reaction(mid, "👍");
    let (chat_jid, _, sender_jid, from_me, _) = react_command(&cmd_rx);
    assert_eq!(chat_jid, DM_JID);
    assert_eq!(sender_jid, None);
    assert!(!from_me);
}

/// The optimistic write and the server's echo of my own
/// reaction are the same write into the actor map: the echo
/// confirms the pending change and the count does not move.
#[test]
pub(super) fn my_reaction_echo_confirms_without_double_counting() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    let mid = open_message(&mut app, &tx, &ctx, alice_group_message());
    tx.send(BackendEvent::ReactionUpdate {
        chat_jid: GROUP_JID.to_owned(),
        message_id: "g1".to_owned(),
        actor: "Alice".to_owned(),
        emoji: "👍".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(mirror_reactions(&app, chat_id, mid), vec![("👍".to_owned(), 1)]);

    app.apply_reaction(mid, "👍");
    assert_eq!(mirror_reactions(&app, chat_id, mid), vec![("👍".to_owned(), 2)]);
    assert_eq!(app.conversation.my_reactions.get(&mid).map(String::as_str), Some("👍"));
    assert!(app.conversation.pending_reactions.contains_key(&mid), "the change awaits settlement");

    tx.send(BackendEvent::ReactionUpdate {
        chat_jid: GROUP_JID.to_owned(),
        message_id: "g1".to_owned(),
        actor: "Me".to_owned(),
        emoji: "👍".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(
        mirror_reactions(&app, chat_id, mid),
        vec![("👍".to_owned(), 2)],
        "the echo does not count me twice"
    );
    assert!(!app.conversation.pending_reactions.contains_key(&mid), "the echo confirms the change");
    assert_eq!(app.conversation.my_reactions.get(&mid).map(String::as_str), Some("👍"));
}

/// My reaction disappearing server-side (removed from
/// another device) converges the local state to the
/// server's set: my picker state clears and my count goes.
#[test]
pub(super) fn server_removal_of_my_reaction_converges() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    let mid = open_message(&mut app, &tx, &ctx, alice_group_message());
    app.apply_reaction(mid, "❤️");
    tx.send(BackendEvent::ReactionUpdate {
        chat_jid: GROUP_JID.to_owned(),
        message_id: "g1".to_owned(),
        actor: "Me".to_owned(),
        emoji: "❤️".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(mirror_reactions(&app, chat_id, mid), vec![("❤️".to_owned(), 1)]);

    tx.send(BackendEvent::ReactionUpdate {
        chat_jid: GROUP_JID.to_owned(),
        message_id: "g1".to_owned(),
        actor: "Me".to_owned(),
        emoji: String::new(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert!(mirror_reactions(&app, chat_id, mid).is_empty(), "my count is gone");
    assert!(!app.conversation.my_reactions.contains_key(&mid), "my picker state clears");
    assert!(
        !app.conversation.reaction_actors.contains_key(&format!("{chat_id}:{mid}")),
        "the emptied actor entry is dropped"
    );
}

/// A reaction the backend reports as failed rolls the
/// optimistic state back to what the server last confirmed,
/// and the failure reaches the notice banner.
#[test]
pub(super) fn failed_group_reaction_rolls_back() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    let mid = open_message(&mut app, &tx, &ctx, alice_group_message());
    tx.send(BackendEvent::ReactionUpdate {
        chat_jid: GROUP_JID.to_owned(),
        message_id: "g1".to_owned(),
        actor: "Alice".to_owned(),
        emoji: "👍".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);

    app.apply_reaction(mid, "❤️");
    let mut optimistic = mirror_reactions(&app, chat_id, mid);
    optimistic.sort();
    assert_eq!(optimistic, vec![("❤️".to_owned(), 1), ("👍".to_owned(), 1)]);
    assert_eq!(app.conversation.my_reactions.get(&mid).map(String::as_str), Some("❤️"));

    tx.send(BackendEvent::ReactionFailed {
        chat_jid: GROUP_JID.to_owned(),
        message_id: "g1".to_owned(),
        message: "Reaction failed: connection lost".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(
        mirror_reactions(&app, chat_id, mid),
        vec![("👍".to_owned(), 1)],
        "only Alice's confirmed reaction remains"
    );
    assert!(!app.conversation.my_reactions.contains_key(&mid), "my optimistic reaction is undone");
    assert!(!app.conversation.pending_reactions.contains_key(&mid), "nothing stays pending");
    let view = app.conversation.conversation.iter().find(|m| m.id == mid).unwrap();
    assert_eq!(view.reactions, vec![("👍".to_owned(), 1)], "the open view rolls back too");
    let notice = app.notice_str().unwrap_or_default().to_owned();
    assert!(notice.contains("Reaction failed"), "the failure is surfaced: {notice}");
}

/// Rolling back a *change* of reaction restores the emoji
/// the server had confirmed before, not an empty state.
#[test]
pub(super) fn failed_reaction_change_restores_the_previous_emoji() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    let mid = open_message(&mut app, &tx, &ctx, alice_group_message());
    app.apply_reaction(mid, "👍");
    tx.send(BackendEvent::ReactionUpdate {
        chat_jid: GROUP_JID.to_owned(),
        message_id: "g1".to_owned(),
        actor: "Me".to_owned(),
        emoji: "👍".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(mirror_reactions(&app, chat_id, mid), vec![("👍".to_owned(), 1)]);

    app.apply_reaction(mid, "❤️");
    assert_eq!(mirror_reactions(&app, chat_id, mid), vec![("❤️".to_owned(), 1)]);

    tx.send(BackendEvent::ReactionFailed {
        chat_jid: GROUP_JID.to_owned(),
        message_id: "g1".to_owned(),
        message: "Reaction failed: connection lost".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(mirror_reactions(&app, chat_id, mid), vec![("👍".to_owned(), 1)]);
    assert_eq!(app.conversation.my_reactions.get(&mid).map(String::as_str), Some("👍"));
}

/// A sent sticker's echo is a Sending sticker bubble, the
/// shape the picker's send files; the backend's own upsert
/// of the same sticker (also a sticker kind, under the
/// backend's own body wording) retires it by kind, leaving
/// one row under the protocol id. When the echo was filed
/// as a photo, the kinds differed and the bodies differed,
/// so the echo could never retire and the sticker showed
/// twice.
#[test]
fn sent_sticker_echo_retires_when_the_upsert_lands() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    let mut echo = Message::mine(9_000_001, "Sticker", "…");
    echo.kind = core::model::MessageKind::Sticker;
    echo.delivery = Some(Delivery::Sending);
    app.session.live.as_mut().unwrap().push_message(chat_id, 1_700_000_000, echo, None);
    let mut upsert = LiveMessage::text("stk-1", DM_JID, None, "[sticker]", 1_700_000_001, true);
    upsert.kind = backend::LiveMessageKind::Media {
        media: backend::MediaKind::Sticker,
        caption: String::new(),
        seconds: 0,
        size_bytes: 10,
    };
    tx.send(BackendEvent::MessageUpsert(upsert)).unwrap();
    drain_all(&mut app, &ctx);
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert_eq!(mirror.len(), 1, "the echo retired into the upsert");
    let row = &mirror[0].1;
    assert_eq!(row.id, message_id(DM_JID, "stk-1"));
    assert!(matches!(row.kind, core::model::MessageKind::Sticker), "got {:?}", row.kind);
}

/// When only the send confirmation arrives, with no
/// upsert, it binds the sticker echo in place: the row
/// takes the protocol id and the Sent state and stays a
/// sticker, so no second row and no kind change follow.
#[test]
fn message_sent_binds_the_sticker_echo_in_place() {
    let (mut app, _tx, _ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    let mut echo = Message::mine(9_000_001, "Sticker", "…");
    echo.kind = core::model::MessageKind::Sticker;
    echo.delivery = Some(Delivery::Sending);
    app.session.live.as_mut().unwrap().push_message(chat_id, 1_700_000_000, echo, None);
    app.apply_message_sent(DM_JID, "stk-1", None);
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert_eq!(mirror.len(), 1);
    let row = &mirror[0].1;
    assert_eq!(row.id, message_id(DM_JID, "stk-1"));
    assert!(matches!(row.kind, core::model::MessageKind::Sticker), "got {:?}", row.kind);
    assert_eq!(row.delivery, Some(Delivery::Sent));
}

/// The borrowed quote header of a comment on a deleted
/// post shows the tombstone, never the deleted post's raw
/// body (CodeRabbit #127: do not borrow the raw body of a
/// deleted parent).
#[test]
fn comment_quote_borrow_shows_the_tombstone_for_a_deleted_parent() {
    let parent_id = message_id(GROUP_JID, "post-1");
    let mut parent = Message::theirs(parent_id, "Alice", "the secret announcement", "09:00");
    parent.deleted = true;
    let entry = vec![(1_700_000_000, parent)];
    let mut converted = Message::theirs(9_000_777, "Bob", "a comment", "09:01");
    converted.comment_parent = Some(parent_id);
    super::comment::borrow_comment_quote(&mut converted, &entry);
    assert_eq!(converted.quoted_sender.as_deref(), Some("Alice"));
    assert_eq!(converted.quoted_body.as_deref(), Some("This message was deleted"));
    assert!(
        !converted.quoted_body.as_deref().unwrap().contains("secret"),
        "a deleted parent's body must never ride into a quote header"
    );

    // An undeleted parent lends its body as before.
    let mut parent = Message::theirs(parent_id, "Alice", "the announcement", "09:00");
    parent.deleted = false;
    let entry = vec![(1_700_000_000, parent)];
    let mut converted = Message::theirs(9_000_778, "Bob", "a comment", "09:01");
    converted.comment_parent = Some(parent_id);
    super::comment::borrow_comment_quote(&mut converted, &entry);
    assert_eq!(converted.quoted_body.as_deref(), Some("the announcement"));
}

/// A comment send's confirmation names the ID the library
/// assigned, not the app-minted ID the echo and its archive
/// row were filed under: the ack migrates the archive row
/// to the assigned ID and advances it to Sent, so the
/// pending row does not stay Sending forever under the
/// minted name (TRIAGE #127 stale pending archive row).
#[test]
fn comment_sent_ack_migrates_the_archive_row_to_the_assigned_id() {
    let (mut app, _tx, _ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, GROUP_JID.to_owned());
    let echo_app_id = message_id(GROUP_JID, "minted-c1");
    let mut echo = Message::mine(echo_app_id, "a comment", "\u{2026}");
    echo.delivery = Some(Delivery::Sending);
    echo.comment_parent = Some(42);
    app.session.live.as_mut().unwrap().push_message(chat_id, 1_700_000_000, echo, None);
    app.session.protocol_ids.insert(echo_app_id, "minted-c1".to_owned());
    let mut archived =
        LiveMessage::text("minted-c1", GROUP_JID, None, "a comment", 1_700_000_000, true);
    archived.delivery = Some(backend::DeliveryState::Sending);
    archived.comment_parent_id = Some("post-1".to_owned());
    app.session
        .live
        .as_ref()
        .unwrap()
        .store
        .as_ref()
        .unwrap()
        .upsert_message(&archived, 0)
        .unwrap();

    app.apply_message_sent(GROUP_JID, "assigned-c1", Some("minted-c1"));

    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert_eq!(mirror.len(), 1);
    assert_eq!(mirror[0].1.id, message_id(GROUP_JID, "assigned-c1"));
    assert_eq!(mirror[0].1.delivery, Some(Delivery::Sent));
    let rows =
        app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(GROUP_JID).unwrap();
    assert_eq!(rows.len(), 1, "the minted row migrated, not duplicated: {rows:?}");
    assert_eq!(rows[0].0.id, "assigned-c1");
    assert_eq!(rows[0].0.delivery, Some(backend::DeliveryState::Sent));
    assert_eq!(rows[0].0.comment_parent_id.as_deref(), Some("post-1"));
}

/// The same confirmation when the backend's own upsert
/// of the confirmed comment landed first: the archive
/// holds both the minted row (Sending, with the user's
/// star on it) and the confirmed row. The ack must end
/// with exactly the confirmed row, advanced to Sent,
/// carrying the star: the rekey drops the minted row,
/// so its flags and the delivery advance must both land
/// on the survivor (CodeRabbit #127: a star on a pending
/// comment can be lost at confirmation).
#[test]
fn comment_ack_after_the_confirmed_upsert_keeps_flags_and_marks_the_survivor_sent() {
    let (mut app, _tx, _ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, GROUP_JID.to_owned());
    let echo_app_id = message_id(GROUP_JID, "minted-c1");
    let mut echo = Message::mine(echo_app_id, "a comment", "\u{2026}");
    echo.delivery = Some(Delivery::Sending);
    echo.comment_parent = Some(42);
    app.session.live.as_mut().unwrap().push_message(chat_id, 1_700_000_000, echo, None);
    app.session.protocol_ids.insert(echo_app_id, "minted-c1".to_owned());
    let mut minted =
        LiveMessage::text("minted-c1", GROUP_JID, None, "a comment", 1_700_000_000, true);
    minted.delivery = Some(backend::DeliveryState::Sending);
    minted.comment_parent_id = Some("post-1".to_owned());
    let mut confirmed =
        LiveMessage::text("assigned-c1", GROUP_JID, None, "a comment", 1_700_000_000, true);
    confirmed.delivery = Some(backend::DeliveryState::Sending);
    confirmed.comment_parent_id = Some("post-1".to_owned());
    {
        let store = app.session.live.as_ref().unwrap().store.as_ref().unwrap();
        store.upsert_message(&minted, store::FLAG_STARRED).unwrap();
        store.upsert_message(&confirmed, 0).unwrap();
    }

    app.apply_message_sent(GROUP_JID, "assigned-c1", Some("minted-c1"));

    let rows =
        app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(GROUP_JID).unwrap();
    assert_eq!(rows.len(), 1, "only the confirmed row survives: {rows:?}");
    assert_eq!(rows[0].0.id, "assigned-c1");
    assert_eq!(
        rows[0].0.delivery,
        Some(backend::DeliveryState::Sent),
        "the survivor advanced to Sent"
    );
    assert_eq!(
        rows[0].1 & store::FLAG_STARRED,
        store::FLAG_STARRED,
        "the pending row's star survived the drop"
    );
}

/// A correlated comment confirmation binds only its own
/// echo: an older plain-text echo still Sending in the same
/// chat must not be settled by the comment's ack, and a
/// confirmation whose correlated echo is unknown binds
/// nothing at all (CodeRabbit #127: a success acknowledgment
/// can bind to the wrong comment echo).
#[test]
fn correlated_comment_ack_binds_only_its_own_echo() {
    let (mut app, _tx, _ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, GROUP_JID.to_owned());
    let text_app_id = message_id(GROUP_JID, "minted-t1");
    let mut text_echo = Message::mine(text_app_id, "a plain text", "\u{2026}");
    text_echo.delivery = Some(Delivery::Sending);
    app.session.live.as_mut().unwrap().push_message(chat_id, 1_700_000_000, text_echo, None);
    app.session.protocol_ids.insert(text_app_id, "minted-t1".to_owned());
    let comment_app_id = message_id(GROUP_JID, "minted-c1");
    let mut comment_echo = Message::mine(comment_app_id, "a comment", "\u{2026}");
    comment_echo.delivery = Some(Delivery::Sending);
    comment_echo.comment_parent = Some(42);
    app.session.live.as_mut().unwrap().push_message(chat_id, 1_700_000_001, comment_echo, None);
    app.session.protocol_ids.insert(comment_app_id, "minted-c1".to_owned());

    // An ack correlated to an echo this chat does not hold
    // settles nothing.
    app.apply_message_sent(GROUP_JID, "assigned-unknown", Some("minted-zz"));
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert!(mirror.iter().all(|row| row.1.delivery == Some(Delivery::Sending)));

    // The comment's ack renames and settles the comment echo
    // alone; the older text echo stays Sending.
    app.apply_message_sent(GROUP_JID, "assigned-c1", Some("minted-c1"));
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    let text_row = mirror.iter().find(|row| row.1.id == text_app_id).unwrap();
    assert_eq!(text_row.1.delivery, Some(Delivery::Sending), "the text echo was stolen");
    let comment_row =
        mirror.iter().find(|row| row.1.id == message_id(GROUP_JID, "assigned-c1")).unwrap();
    assert_eq!(comment_row.1.delivery, Some(Delivery::Sent));
}

/// An own-message upsert retires a pending echo only
/// when the comment parentage matches: a comment
/// upsert arriving before its acknowledgment must not
/// retire a plain echo of the same body, and a plain
/// upsert must not retire a comment echo (CodeRabbit
/// #127 architecture: upsert can replace a Sending echo
/// by body alone, without comparing comment parents).
/// A comment upsert with the matching parent still
/// retires its own echo.
#[test]
fn upsert_retires_only_the_echo_with_matching_comment_parentage() {
    let (mut app, _tx, _ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, GROUP_JID.to_owned());
    let parent_app_id = message_id(GROUP_JID, "post-1");
    let plain_app_id = message_id(GROUP_JID, "minted-t1");
    let mut plain_echo = Message::mine(plain_app_id, "same body", "\u{2026}");
    plain_echo.delivery = Some(Delivery::Sending);
    app.session.live.as_mut().unwrap().push_message(chat_id, 1_700_000_000, plain_echo, None);
    app.session.protocol_ids.insert(plain_app_id, "minted-t1".to_owned());

    // The comment's own upsert lands first, same body:
    // the plain echo is a different send and stays.
    let mut comment_upsert =
        LiveMessage::text("assigned-c1", GROUP_JID, None, "same body", 1_700_000_001, true);
    comment_upsert.comment_parent_id = Some("post-1".to_owned());
    app.apply_message_upsert(&comment_upsert);
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert_eq!(mirror.len(), 2, "the comment filed beside the plain echo: {mirror:?}");
    let plain_row = mirror.iter().find(|row| row.1.id == plain_app_id).unwrap();
    assert_eq!(plain_row.1.delivery, Some(Delivery::Sending), "the plain echo was retired");
    let comment_row =
        mirror.iter().find(|row| row.1.id == message_id(GROUP_JID, "assigned-c1")).unwrap();
    assert_eq!(comment_row.1.comment_parent, Some(parent_app_id));

    // And the mirror image: a plain upsert of the same
    // body must not retire a pending comment echo.
    let comment_app_id = message_id(GROUP_JID, "minted-c2");
    let mut comment_echo = Message::mine(comment_app_id, "same body", "\u{2026}");
    comment_echo.delivery = Some(Delivery::Sending);
    comment_echo.comment_parent = Some(parent_app_id);
    app.session.live.as_mut().unwrap().push_message(chat_id, 1_700_000_002, comment_echo, None);
    app.session.protocol_ids.insert(comment_app_id, "minted-c2".to_owned());
    let plain_upsert =
        LiveMessage::text("assigned-t1", GROUP_JID, None, "same body", 1_700_000_003, true);
    app.apply_message_upsert(&plain_upsert);
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    let comment_echo_row = mirror.iter().find(|row| row.1.id == comment_app_id).unwrap();
    assert_eq!(
        comment_echo_row.1.delivery,
        Some(Delivery::Sending),
        "the comment echo was retired by a plain upsert"
    );

    // The matching comment upsert still retires it.
    let mut own_upsert =
        LiveMessage::text("assigned-c2", GROUP_JID, None, "same body", 1_700_000_004, true);
    own_upsert.comment_parent_id = Some("post-1".to_owned());
    app.apply_message_upsert(&own_upsert);
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert!(
        mirror.iter().all(|row| row.1.id != comment_app_id),
        "the matching comment upsert retires its echo"
    );
    let own_row =
        mirror.iter().find(|row| row.1.id == message_id(GROUP_JID, "assigned-c2")).unwrap();
    assert_eq!(own_row.1.comment_parent, Some(parent_app_id));
}

/// A failed comment resends through the comment send path
/// with its parent linkage, not as a plain text (TRIAGE
/// #127 retried comment loses its parent).
#[test]
fn resend_of_a_failed_comment_goes_out_as_a_comment() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, GROUP_JID.to_owned());
    let parent_app_id = message_id(GROUP_JID, "post-1");
    let post = Message::theirs(parent_app_id, "Alice", "the announcement", "09:00");
    app.session.live.as_mut().unwrap().push_message(chat_id, 1_700_000_000, post, None);
    app.session.protocol_ids.insert(parent_app_id, "post-1".to_owned());
    app.session.sender_jids.insert(parent_app_id, ALICE_JID.to_owned());
    let echo_app_id = message_id(GROUP_JID, "minted-c1");
    let mut echo = Message::mine(echo_app_id, "a comment", "\u{2026}");
    echo.delivery = Some(Delivery::Failed);
    echo.comment_parent = Some(parent_app_id);
    app.session.live.as_mut().unwrap().push_message(chat_id, 1_700_000_001, echo, None);
    app.session.protocol_ids.insert(echo_app_id, "minted-c1".to_owned());

    assert!(app.resend_failed_message(echo_app_id));
    match cmd_rx.try_recv() {
        Ok(BackendCommand::SendComment {
            chat_jid,
            send_id,
            parent_id,
            parent_sender_jid,
            parent_from_me,
            body,
        }) => {
            assert_eq!(chat_jid, GROUP_JID);
            assert_eq!(send_id.as_deref(), Some("minted-c1"));
            assert_eq!(parent_id, "post-1");
            assert_eq!(parent_sender_jid.as_deref(), Some(ALICE_JID));
            assert!(!parent_from_me);
            assert_eq!(body, "a comment");
        }
        other => panic!("expected a SendComment resend, got {other:?}"),
    }
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    let echo = mirror.iter().find(|(_, m)| m.id == echo_app_id).unwrap();
    assert_eq!(echo.1.delivery, Some(Delivery::Sending));
}

/// A media send is archived under its compose-time
/// protocol ID from the echo on, the way a text send is:
/// the confirmation only advances the archived row's
/// delivery, so a quit before the confirming upsert lands
/// cannot lose a send the server already accepted.
#[test]
fn a_media_send_is_archived_under_its_protocol_id_from_the_echo() {
    let (mut app, _tx, _ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, DM_JID.to_owned());
    app.echo_live_media(
        chat_id,
        core::model::MessageKind::Image { caption: String::new(), view_once: false },
        "photo.jpg",
        "proto-media-1",
    );
    // The echo alone already archives the row as Sending.
    let rows = app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(DM_JID).unwrap();
    assert_eq!(rows.len(), 1, "the media echo left no archive row");
    assert_eq!(rows[0].0.id, "proto-media-1");
    assert_eq!(rows[0].0.delivery, Some(backend::DeliveryState::Sending));
    // The mirror row is filed under the same identity.
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert_eq!(mirror.len(), 1);
    assert_eq!(mirror[0].1.id, message_id(DM_JID, "proto-media-1"));
    // The confirmation advances the archived row to Sent.
    app.apply_message_sent(DM_JID, "proto-media-1", None);
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert_eq!(mirror[0].1.delivery, Some(Delivery::Sent));
    let rows = app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(DM_JID).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0.delivery, Some(backend::DeliveryState::Sent));
}

/// A confirming upsert retires its own echo: with two
/// photo sends pending, the second send's upsert must
/// land on the second echo's slot (the exact-ID row),
/// never on the first echo, which a content scan takes
/// because it is the oldest Sending photo.
#[test]
fn a_confirming_upsert_retires_its_own_echo_not_an_older_one() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, DM_JID.to_owned());
    app.echo_live_media(
        chat_id,
        core::model::MessageKind::Image { caption: String::new(), view_once: false },
        "first.jpg",
        "proto-a",
    );
    app.echo_live_media(
        chat_id,
        core::model::MessageKind::Image { caption: String::new(), view_once: false },
        "second.jpg",
        "proto-b",
    );
    let mut upsert = LiveMessage::text("proto-b", DM_JID, None, "second.jpg", 1_900_000_000, true);
    upsert.kind = backend::LiveMessageKind::Media {
        media: backend::MediaKind::Photo,
        caption: String::new(),
        seconds: 0,
        size_bytes: 10,
    };
    tx.send(BackendEvent::MessageUpsert(upsert)).unwrap();
    drain_all(&mut app, &ctx);
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert_eq!(mirror.len(), 2, "each send keeps exactly one row");
    let a_rows: Vec<&(i64, Message)> =
        mirror.iter().filter(|(_, m)| m.id == message_id(DM_JID, "proto-a")).collect();
    assert_eq!(a_rows.len(), 1, "the first send's echo survives the second send's upsert");
    assert_eq!(a_rows[0].1.delivery, Some(Delivery::Sending), "the first send is still pending");
    let b_count = mirror.iter().filter(|(_, m)| m.id == message_id(DM_JID, "proto-b")).count();
    assert_eq!(b_count, 1, "the second send has exactly one row");
}

/// A backend crash fails every pending echo in the
/// archive as well as the mirror: the compose-time rows
/// must not reload as Sending on the next start, or the
/// resend path, which requires Failed, refuses them.
#[test]
fn a_crash_fails_pending_echoes_in_the_archive_too() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, DM_JID.to_owned());
    app.echo_live_media(
        chat_id,
        core::model::MessageKind::Image { caption: String::new(), view_once: false },
        "photo.jpg",
        "proto-crash-1",
    );
    tx.send(BackendEvent::Crashed { summary: "boom".to_owned(), restarted: false }).unwrap();
    drain_all(&mut app, &ctx);
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert_eq!(mirror[0].1.delivery, Some(Delivery::Failed));
    let rows = app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(DM_JID).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].0.delivery,
        Some(backend::DeliveryState::Failed),
        "the archived row must reload as Failed, not Sending"
    );
}

/// A media echo that completes after the user switched
/// chats still files in the target chat: the send finishing
/// late must not cost the archive row, or a quit before the
/// confirming upsert loses a send the server already
/// accepted.
#[test]
fn a_media_echo_after_a_chat_switch_is_archived() {
    let (mut app, _tx, _ctx, _cmd_rx) = live_app();
    let other_id = jid_id(GROUP_JID);
    app.chatlist.selected_chat = jid_id(DM_JID);
    app.session.live.as_mut().unwrap().jids.insert(other_id, GROUP_JID.to_owned());
    app.echo_live_media(
        other_id,
        core::model::MessageKind::Video { caption: "party".to_owned(), view_once: false, secs: 3 },
        "party",
        "proto-media-1",
    );
    let rows =
        app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(GROUP_JID).unwrap();
    assert_eq!(rows.len(), 1, "the late-completing media echo left no archive row");
    assert_eq!(rows[0].0.delivery, Some(backend::DeliveryState::Sending));
}

/// The location echo takes the same archived path, with
/// the location kind preserved in the stored row.
#[test]
fn a_location_send_is_archived_under_its_protocol_id() {
    let (mut app, _tx, _ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, DM_JID.to_owned());
    app.echo_live_media(
        chat_id,
        core::model::MessageKind::Location {
            name: "Office".to_owned(),
            latitude: -1.2,
            longitude: 116.8,
        },
        "Location",
        "proto-loc-1",
    );
    let rows = app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(DM_JID).unwrap();
    assert_eq!(rows.len(), 1, "the location echo left no archive row");
    assert_eq!(rows[0].0.id, "proto-loc-1");
    assert!(
        matches!(rows[0].0.kind, backend::LiveMessageKind::Location { .. }),
        "got {:?}",
        rows[0].0.kind
    );
}

/// Control for the media pair: the text send path
/// archives its pending echo at compose time.
/// a send whose backend
/// dispatch fails files no Sending echo: the echo is
/// born Failed, in the mirror and in the archive, so
/// it can be resent instead of spinning forever.
#[test]
fn a_send_whose_dispatch_fails_files_no_sending_echo() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, DM_JID.to_owned());
    drop(cmd_rx);
    app.send_live_text("hello", None, &[]);
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert!(
        mirror.iter().all(|(_, m)| m.delivery != Some(Delivery::Sending)),
        "no Sending echo may be filed when the dispatch failed"
    );
    let rows = app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(DM_JID).unwrap();
    assert!(
        rows.iter().all(|(m, _)| m.delivery != Some(backend::DeliveryState::Sending)),
        "no Sending row may be archived when the dispatch failed"
    );
}

/// a resend whose own dispatch fails leaves the
/// echo Failed in the mirror and in the archive, so it
/// stays resendable instead of stranding at Sending.
#[test]
fn a_resend_whose_dispatch_fails_keeps_the_echo_failed() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, DM_JID.to_owned());
    drop(cmd_rx);
    app.send_live_text("hello", None, &[]);
    let echo_id = app.session.live.as_ref().unwrap().messages[&chat_id]
        .last()
        .map(|(_, m)| m.id)
        .expect("the failed send filed its echo");
    assert!(app.resend_failed_message(echo_id), "the failed echo is resendable");
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert!(
        mirror.iter().all(|(_, m)| m.delivery == Some(Delivery::Failed)),
        "the echo stays Failed in the mirror when the resend dispatch fails"
    );
    let rows = app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(DM_JID).unwrap();
    assert!(
        rows.iter().all(|(m, _)| m.delivery == Some(backend::DeliveryState::Failed)),
        "the archived row stays Failed when the resend dispatch fails"
    );
}

/// a poll creation whose dispatch fails keeps
/// the error notice the outcome path set (never the
/// creating-poll Busy notice no event can clear) and
/// gives the draft back.
#[test]
fn a_poll_creation_whose_dispatch_fails_restores_the_draft() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, DM_JID.to_owned());
    app.conversation.composer.poll_draft = Some(crate::state::PollDraft {
        question: "Lunch?".to_owned(),
        options: vec!["Yes".to_owned(), "No".to_owned()],
        multiple: false,
        quiz: false,
        correct: None,
    });
    drop(cmd_rx);
    app.send_poll_draft();
    let draft = app.conversation.composer.poll_draft.as_ref().expect("the draft is restored");
    assert_eq!(draft.question, "Lunch?");
    assert_eq!(draft.options.len(), 2);
    let notice = app.shell.notice.as_ref().expect("a notice stands");
    assert_ne!(notice.kind, crate::state::NoticeKind::Busy, "the Busy notice must not stand");
    assert_eq!(notice.text, crate::i18n::t("notice.dispatch_failed"));
}

/// a contact send whose dispatch fails must
/// leave the dispatch-failure error standing, not the
/// sending-contact Busy notice no event can clear.
#[test]
fn a_contact_send_whose_dispatch_fails_keeps_the_error_notice() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, DM_JID.to_owned());
    drop(cmd_rx);
    app.send_contact_card(chat_id, "Ada", "+62000");
    let notice = app.shell.notice.as_ref().expect("a notice stands");
    assert_ne!(notice.kind, crate::state::NoticeKind::Busy, "the Busy notice must not stand");
    assert_eq!(notice.text, crate::i18n::t("notice.dispatch_failed"));
}

/// a status post whose dispatch fails must
/// not strand the posting flag: it clears only in the
/// backend's answer handlers, and no answer can arrive
/// for a command that never left.
#[test]
fn a_status_post_whose_dispatch_fails_does_not_strand_the_posting_flag() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    app.panels.updates.draft = "hello".to_owned();
    app.panels.updates.status_privacy_mode = "share_with".to_owned();
    app.panels.updates.status_privacy_list = vec![DM_JID.to_owned()];
    drop(cmd_rx);
    app.post_my_status();
    assert!(!app.panels.updates.posting, "the composer must not stay disabled");
}

/// a status reply whose dispatch fails must
/// not be announced as sent: the dispatch error stands
/// instead of the reply-sent success notice.
#[test]
fn a_status_reply_whose_dispatch_fails_is_not_announced_as_sent() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    app.apply_status_received(backend::LiveStatus {
        id: "s1".to_owned(),
        author_jid: DM_JID.to_owned(),
        author_name: Some("Ada".to_owned()),
        body: "morning".to_owned(),
        timestamp: 1_000,
        from_me: false,
        kind: backend::LiveMessageKind::Text,
        background_argb: None,
        reactions: Vec::new(),
        my_reaction: None,
        photo_ref: None,
        photo_thumbnail: None,
        video_ref: None,
        video_thumbnail: None,
        poster_ref: None,
        video_width: None,
        video_height: None,
    });
    app.open_status_viewer(Some(DM_JID.to_owned()), false, 0);
    app.panels.updates.viewer.as_mut().unwrap().reply = "hi".to_owned();
    drop(cmd_rx);
    app.send_status_reply();
    let notice = app.shell.notice.as_ref().expect("a notice stands");
    assert_eq!(notice.text, crate::i18n::t("notice.dispatch_failed"));
}

/// A group creation whose dispatch fails keeps its form and
/// arms no pending flag; the error stands for the page.
#[test]
fn a_group_creation_whose_dispatch_fails_keeps_its_form() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    app.chatlist.chats = core::model::demo_chats();
    let guest = app.new_chat_contacts().into_iter().next().expect("a demo contact");
    app.panels.groups.create_name = "Study".to_owned();
    app.panels.groups.create_participants = vec![guest];
    drop(cmd_rx);
    assert!(!app.do_create_group(), "the page stays open on a dispatch failure");
    assert!(!app.panels.groups.create_pending);
    assert_eq!(app.panels.groups.create_name, "Study");
    assert_eq!(app.panels.groups.create_participants.len(), 1);
    let notice = app.shell.notice.as_ref().expect("a notice stands");
    assert_eq!(notice.text, crate::i18n::t("notice.dispatch_failed"));
}

/// a community creation whose dispatch fails
/// keeps its form and the error; the dialog stays open.
#[test]
fn a_community_creation_whose_dispatch_fails_keeps_its_form() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    app.panels.community_create_name = "Study".to_owned();
    drop(cmd_rx);
    assert!(!app.do_create_community(), "the dialog stays open on a dispatch failure");
    assert_eq!(app.panels.community_create_name, "Study");
    let notice = app.shell.notice.as_ref().expect("a notice stands");
    assert_eq!(notice.text, crate::i18n::t("notice.dispatch_failed"));
}

/// a subgroup creation whose dispatch fails
/// keeps its name and the error.
#[test]
fn a_subgroup_creation_whose_dispatch_fails_keeps_its_name() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    let parent_id = jid_id("120363000000000001@g.us");
    app.session.live.as_mut().unwrap().jids.insert(parent_id, "120363000000000001@g.us".to_owned());
    app.panels.community_subgroup_name = "Announcements".to_owned();
    drop(cmd_rx);
    app.create_community_subgroup(parent_id);
    assert_eq!(app.panels.community_subgroup_name, "Announcements");
    let notice = app.shell.notice.as_ref().expect("a notice stands");
    assert_eq!(notice.text, crate::i18n::t("notice.dispatch_failed"));
}

/// the community link, unlink, remove-member
/// and deactivate arms keep the dispatch error standing
/// instead of overwriting it with their Busy notice.
#[test]
fn community_admin_arms_keep_the_error_on_dispatch_failure() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    let parent_id = jid_id("120363000000000001@g.us");
    let group_id = jid_id("120363000000000002@g.us");
    {
        let s = app.session.live.as_mut().unwrap();
        s.jids.insert(parent_id, "120363000000000001@g.us".to_owned());
        s.jids.insert(group_id, "120363000000000002@g.us".to_owned());
    }
    drop(cmd_rx);
    app.link_community_group(parent_id, group_id);
    assert_eq!(
        app.shell.notice.as_ref().expect("a notice stands").text,
        crate::i18n::t("notice.dispatch_failed"),
        "link leg"
    );
    app.unlink_community_group(parent_id, group_id);
    assert_eq!(
        app.shell.notice.as_ref().expect("a notice stands").text,
        crate::i18n::t("notice.dispatch_failed"),
        "unlink leg"
    );
    app.remove_community_member(parent_id, "+62000".to_owned());
    assert_eq!(
        app.shell.notice.as_ref().expect("a notice stands").text,
        crate::i18n::t("notice.dispatch_failed"),
        "remove leg"
    );
    app.deactivate_community(parent_id);
    assert_eq!(
        app.shell.notice.as_ref().expect("a notice stands").text,
        crate::i18n::t("notice.dispatch_failed"),
        "deactivate leg"
    );
}

/// a call-link creation or preview whose
/// dispatch fails arms no busy flag: the flag clears
/// only in the CallLinkCreated, CallLinkPreview and
/// CallLinkFailed event arms, which a command that
/// never left cannot produce.
#[test]
fn a_call_link_dispatch_failure_arms_no_busy_flag() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    drop(cmd_rx);
    app.start_call_link_create();
    assert!(!app.calls.link_busy, "the create dialog must not strand busy");
    app.start_call_link_preview();
    assert!(!app.calls.link_busy, "the join dialog must not strand busy");
}

/// a new-chat lookup whose dispatch fails
/// releases its checking flag, so a later lookup can
/// still run.
#[test]
fn a_new_chat_lookup_whose_dispatch_fails_releases_checking() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    app.panels.new_chat.phone = "+62000".to_owned();
    drop(cmd_rx);
    app.start_new_chat_lookup();
    assert_eq!(app.panels.new_chat.checking, None, "the lookup must not strand");
}

/// a join-by-link whose dispatch fails keeps
/// the link and the dialog.
#[test]
fn a_join_whose_dispatch_fails_keeps_the_link_and_dialog() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    app.panels.groups.join_link_input = "https://chat.whatsapp.com/abc".to_owned();
    drop(cmd_rx);
    assert!(!app.do_join_group(), "the dialog stays open on a dispatch failure");
    assert_eq!(app.panels.groups.join_link_input, "https://chat.whatsapp.com/abc");
}

/// a participant add whose dispatch fails
/// arms no awaiting entry and keeps the dispatch error.
#[test]
fn a_participant_add_whose_dispatch_fails_arms_nothing() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    let chat_id = jid_id("120363000000000002@g.us");
    app.session.live.as_mut().unwrap().jids.insert(chat_id, "120363000000000002@g.us".to_owned());
    app.panels.groups.share_history = false;
    drop(cmd_rx);
    app.group_participant_op(chat_id, Some("+62000".to_owned()), backend::ParticipantOp::Add);
    assert_eq!(app.panels.groups.participant_add_awaiting, None);
    let notice = app.shell.notice.as_ref().expect("a notice stands");
    assert_eq!(notice.text, crate::i18n::t("notice.dispatch_failed"));
}

/// a status delete whose dispatch fails
/// releases the viewer's deleting flag.
#[test]
fn a_status_delete_whose_dispatch_fails_releases_the_viewer() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    app.apply_status_received(backend::LiveStatus {
        id: "m1".to_owned(),
        author_jid: String::new(),
        author_name: None,
        body: "mine".to_owned(),
        timestamp: 1_000,
        from_me: true,
        kind: backend::LiveMessageKind::Text,
        background_argb: None,
        reactions: Vec::new(),
        my_reaction: None,
        photo_ref: None,
        photo_thumbnail: None,
        video_ref: None,
        video_thumbnail: None,
        poster_ref: None,
        video_width: None,
        video_height: None,
    });
    app.open_status_viewer(None, true, 0);
    app.panels.updates.last_audience = vec!["123@s.whatsapp.net".to_owned()];
    drop(cmd_rx);
    app.delete_my_status("m1");
    assert!(
        !app.panels.updates.viewer.as_ref().unwrap().deleting,
        "the viewer must not strand in its Deleting state"
    );
}

#[test]
fn a_text_send_archives_its_pending_echo() {
    let (mut app, _tx, _ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, DM_JID.to_owned());
    app.send_live_text("hello", None, &[]);
    let rows = app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(DM_JID).unwrap();
    assert_eq!(rows.len(), 1, "the text send's pending echo is archived");
    assert_eq!(rows[0].0.delivery, Some(backend::DeliveryState::Sending));
}

/// A contact send mints its protocol ID at compose time
/// and files its own echo, so its confirmation binds the
/// card and cannot steal another send's pending echo
/// through the oldest-pending fallback: a photo still
/// uploading in the same chat stays Sending under its
/// own ID, in mirror and archive, until its own
/// confirmation lands.
#[test]
fn a_contact_confirmation_cannot_steal_a_pending_media_echo() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    let chat_id = jid_id(DM_JID);
    app.chatlist.selected_chat = chat_id;
    app.session.live.as_mut().unwrap().jids.insert(chat_id, DM_JID.to_owned());
    app.echo_live_media(
        chat_id,
        core::model::MessageKind::Image { caption: String::new(), view_once: false },
        "photo.jpg",
        "proto-media-1",
    );
    app.send_contact_card(chat_id, "Ada", "628111");
    // The command carries the ID minted at compose time.
    let mut contact_id = None;
    while let Ok(cmd) = cmd_rx.try_recv() {
        if let backend::BackendCommand::SendContact { send_id, .. } = cmd {
            contact_id = send_id;
        }
    }
    let contact_id = contact_id.expect("the contact send carries a minted id");
    assert_ne!(contact_id, "proto-media-1");
    // Both echoes are filed, and both sends are archived
    // from their echoes.
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    assert_eq!(mirror.len(), 2);
    let rows = app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(DM_JID).unwrap();
    assert_eq!(rows.len(), 2, "both sends are archived from their echoes");
    // The contact's confirmation binds the card alone.
    app.apply_message_sent(DM_JID, &contact_id, None);
    let mirror = &app.session.live.as_ref().unwrap().messages[&chat_id];
    let media = mirror.iter().find(|row| row.1.id == message_id(DM_JID, "proto-media-1")).unwrap();
    assert_eq!(media.1.delivery, Some(Delivery::Sending), "the media echo was stolen");
    let contact = mirror.iter().find(|row| row.1.id == message_id(DM_JID, &contact_id)).unwrap();
    assert_eq!(contact.1.delivery, Some(Delivery::Sent));
    let rows = app.session.live.as_ref().unwrap().store.as_ref().unwrap().messages(DM_JID).unwrap();
    let media_row = rows.iter().find(|row| row.0.id == "proto-media-1").unwrap();
    assert_eq!(media_row.0.delivery, Some(backend::DeliveryState::Sending));
    let contact_row = rows.iter().find(|row| row.0.id == contact_id).unwrap();
    assert_eq!(contact_row.0.delivery, Some(backend::DeliveryState::Sent));
}
