//! Mention badge tests: the chat-list @ count the live
//! conversion used to hard-code to zero. Arrival raises it,
//! reads clear or cap it, a self read receipt drops the
//! cleared messages' share, the derivation rebuilds it from
//! the unread tail, and an outgoing send files its mention
//! set on the local echo. Driven through the live harness
//! the changed-state suites share.

use super::star_pin_tests::{drain_all, live_app, sent_commands};
use super::*;
use crate::state::App;

const GROUP_JID: &str = "120363001234567890@g.us";
const ALICE_JID: &str = "6281111111111@s.whatsapp.net";
const BOB_JID: &str = "6281222222222@s.whatsapp.net";

fn feed(app: &mut App, tx: &std::sync::mpsc::Sender<BackendEvent>, ctx: &egui::Context, msg: LiveMessage) {
    tx.send(BackendEvent::MessageUpsert(msg)).unwrap();
    drain_all(app, ctx);
}

/// One incoming group message from Alice; `mentions` is the
/// wire's mentioned-JID list the message carries.
fn group_message(id: &str, ts: i64, mentions: &[&str]) -> LiveMessage {
    let mut msg = LiveMessage::text(
        id,
        GROUP_JID,
        Some("Alice".to_owned()),
        "hello group",
        ts,
        false,
    );
    msg.sender_jid = Some(ALICE_JID.to_owned());
    msg.mentions = mentions.iter().map(|s| (*s).to_owned()).collect();
    msg
}

fn badge(app: &App, chat_id: u64) -> (u32, u32) {
    app.chatlist
        .chats
        .iter()
        .find(|c| c.id == chat_id)
        .map_or((0, 0), |c| (c.unread, c.mentions))
}

/// A message that mentions the account (the fake session's
/// own JID) raises the @ badge beside the unread count; one
/// that mentions somebody else does not. A read clears
/// both, and an adopted unread count caps the badge at the
/// tail it can name.
#[test]
fn mention_arrival_raises_the_badge_and_reads_settle_it() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    feed(&mut app, &tx, &ctx, group_message("m1", 1_700_000_000, &[backend::fake::FAKE_OWN_JID]));
    feed(&mut app, &tx, &ctx, group_message("m2", 1_700_000_100, &[BOB_JID]));
    assert_eq!(badge(&app, chat_id), (2, 1), "one of two arrivals mentions the account");
    // An adopted count of one caps the badge at the tail.
    app.apply_chat_read_changed(chat_id, false, 1);
    assert_eq!(badge(&app, chat_id), (1, 1));
    app.apply_chat_read_changed(chat_id, true, 0);
    assert_eq!(badge(&app, chat_id), (0, 0), "a read clears the badge with the count");
}

/// A history-seeded chat: the seed's unread count already
/// holds the history messages, so arrivals must not raise
/// it again, but the seed never carried a mention count,
/// so the badge counts each seeded mention once, on its
/// first filing only.
#[test]
fn seeded_history_mentions_count_once_in_the_badge() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    tx.send(BackendEvent::ChatUpsert(LiveChat {
        jid: GROUP_JID.to_owned(),
        title: "Seeded group".to_owned(),
        kind: LiveChatKind::Group,
        preview: String::new(),
        preview_sender: None,
        timestamp: 1_700_000_200,
        unread: 2,
        unread_reported: true,
        archived: false,
        locked: false,
        pinned: false,
        ephemeral_secs: 0,
        muted: false,
        mute_until: 0,
        parent_jid: None,
        is_parent: false,
        from_history: true,
    }))
    .unwrap();
    drain_all(&mut app, &ctx);
    let mut mentioning = group_message("h1", 1_700_000_000, &[backend::fake::FAKE_OWN_JID]);
    mentioning.from_history = true;
    let mut plain = group_message("h2", 1_700_000_100, &[]);
    plain.from_history = true;
    feed(&mut app, &tx, &ctx, mentioning.clone());
    feed(&mut app, &tx, &ctx, plain);
    assert_eq!(
        badge(&app, chat_id),
        (2, 1),
        "the seed's count stands and the mention joins the badge"
    );
    feed(&mut app, &tx, &ctx, mentioning);
    assert_eq!(badge(&app, chat_id), (2, 1), "a redelivery counts nothing twice");
}

/// A self read receipt (a read on another device) drops
/// the unread count by the messages it cleared and the
/// mention badge by the cleared messages that mentioned
/// the account; a redelivered receipt drops nothing more.
#[test]
fn self_read_receipt_drops_the_cleared_mention_share() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    feed(&mut app, &tx, &ctx, group_message("m1", 1_700_000_000, &[backend::fake::FAKE_OWN_JID]));
    feed(&mut app, &tx, &ctx, group_message("m2", 1_700_000_100, &[]));
    feed(&mut app, &tx, &ctx, group_message("m3", 1_700_000_200, &[backend::fake::FAKE_OWN_JID]));
    assert_eq!(badge(&app, chat_id), (3, 2));
    app.apply_self_read_receipt(chat_id, &["m1".to_owned()]);
    assert_eq!(badge(&app, chat_id), (2, 1), "one cleared, and it carried a mention");
    app.apply_self_read_receipt(chat_id, &["m1".to_owned()]);
    assert_eq!(badge(&app, chat_id), (2, 1), "a redelivered receipt adopts nothing twice");
}

/// The derivation rebuilds the badge from the unread tail:
/// the seam the archive install and the own-profile
/// landing share, for chat rows the conversion installed
/// with a zero.
#[test]
fn refresh_rebuilds_the_badge_from_the_unread_tail() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    feed(&mut app, &tx, &ctx, group_message("m1", 1_700_000_000, &[backend::fake::FAKE_OWN_JID]));
    feed(&mut app, &tx, &ctx, group_message("m2", 1_700_000_100, &[BOB_JID]));
    if let Some(c) = app.chatlist.chats.iter_mut().find(|c| c.id == chat_id) {
        c.mentions = 0;
    }
    app.refresh_mention_badges();
    assert_eq!(badge(&app, chat_id), (2, 1), "the tail re-derives the badge");
    app.apply_chat_read_changed(chat_id, true, 0);
    app.refresh_mention_badges();
    assert_eq!(badge(&app, chat_id), (0, 0), "an empty tail derives an empty badge");
}

/// An outgoing send files its mention set on the local
/// echo (the side table the bubble highlights from), on
/// the archived echo (so a resend keeps it), and on the
/// dispatched command (so the wire carries it).
#[test]
fn send_live_text_files_its_mentions_on_the_echo() {
    let (mut app, tx, ctx, cmd_rx) = live_app();
    let chat_id = jid_id(GROUP_JID);
    feed(&mut app, &tx, &ctx, group_message("m1", 1_700_000_000, &[]));
    app.chatlist.selected_chat = chat_id;
    let set = vec![ALICE_JID.to_owned()];
    app.send_live_text("hi @6281111111111", None, &set);
    let sent = sent_commands(&cmd_rx);
    let (proto, carried) = sent
        .iter()
        .find_map(|c| match c {
            BackendCommand::SendText { send_id, mentions, .. } => {
                Some((send_id.clone(), mentions.clone()))
            }
            _ => None,
        })
        .expect("a SendText command was dispatched");
    assert_eq!(carried, set, "the command carries the mention set");
    let proto = proto.expect("the command carries its send id");
    let echo_id = message_id(GROUP_JID, &proto);
    let session = app.session.live.as_ref().unwrap();
    assert_eq!(
        session.message_mentions.get(&echo_id),
        Some(&set),
        "the echo's mentions are filed in the side table"
    );
    let store = session.store.as_ref().unwrap();
    let rows = store.messages(GROUP_JID).unwrap();
    let echo = rows
        .iter()
        .map(|(m, _)| m)
        .find(|m| m.id == proto && m.from_me)
        .expect("the echo was archived");
    assert_eq!(echo.mentions, set, "the archived echo carries the set for a resend");
}
