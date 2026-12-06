// Burst-drain tests: receipts, presence, typing, contacts and group pictures under a full event burst.

/// The message-info popover renders exactly what the
/// receipt log holds for a message (draw_message_info
/// reads `receipt_log` for its rows), so the log's
/// population from Receipt events is the feature: kinds
/// in arrival order, each stamped with its own event
/// time, kept per message.
#[test]
pub(super) fn receipt_events_populate_the_message_info_log() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    app.chatlist.selected_chat = jid_id(CHAT_JID);
    for (id, body, ts) in [("mine-1", "first", BASE_TS), ("mine-2", "second", BASE_TS + 1)] {
        tx.send(BackendEvent::MessageUpsert(LiveMessage::text(id, CHAT_JID, None, body, ts, true)))
            .unwrap();
    }
    tx.send(BackendEvent::Receipt {
        chat_jid: CHAT_JID.to_owned(),
        message_ids: vec!["mine-1".to_owned()],
        kind: ReceiptKind::Sent,
        at: BASE_TS + 600,
        actor: None,
    })
    .unwrap();
    tx.send(BackendEvent::Receipt {
        chat_jid: CHAT_JID.to_owned(),
        message_ids: vec!["mine-1".to_owned()],
        kind: ReceiptKind::Delivered,
        at: BASE_TS + 1_200,
        actor: None,
    })
    .unwrap();
    // One receipt event can cover several messages at once.
    tx.send(BackendEvent::Receipt {
        chat_jid: CHAT_JID.to_owned(),
        message_ids: vec!["mine-1".to_owned(), "mine-2".to_owned()],
        kind: ReceiptKind::Read,
        at: BASE_TS + 1_800,
        actor: Some("6281234567890@s.whatsapp.net".to_owned()),
    })
    .unwrap();
    drain_all(&mut app, &ctx);

    let mid1 = message_id(CHAT_JID, "mine-1");
    assert_eq!(
        app.session.receipt_log.get(&mid1),
        Some(&vec![
            (ReceiptKind::Sent, fmt_time(BASE_TS + 600), None),
            (ReceiptKind::Delivered, fmt_time(BASE_TS + 1_200), None),
            (
                ReceiptKind::Read,
                fmt_time(BASE_TS + 1_800),
                Some("6281234567890@s.whatsapp.net".to_owned())
            ),
        ]),
        "every receipt lands in the log, in order, with its own time"
    );
    let mid2 = message_id(CHAT_JID, "mine-2");
    assert_eq!(
        app.session.receipt_log.get(&mid2),
        Some(&vec![(ReceiptKind::Read, fmt_time(BASE_TS + 1_800), Some("6281234567890@s.whatsapp.net".to_owned()))]),
        "the shared receipt logs once for the other message too"
    );
    let mine = stored_messages(&app).iter().find(|(_, m)| m.id == mid1).unwrap();
    assert_eq!(mine.1.delivery, Some(Delivery::Read), "the log and the ticks agree");
}

/// The log is bounded per message: a
/// long receipt history keeps only the newest entries.
#[test]
pub(super) fn receipt_log_keeps_only_the_newest_entries() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    app.chatlist.selected_chat = jid_id(CHAT_JID);
    tx.send(BackendEvent::MessageUpsert(LiveMessage::text(
        "mine-1", CHAT_JID, None, "tracked", BASE_TS, true,
    )))
    .unwrap();
    for i in 0..40i64 {
        tx.send(BackendEvent::Receipt {
            chat_jid: CHAT_JID.to_owned(),
            message_ids: vec!["mine-1".to_owned()],
            kind: ReceiptKind::Delivered,
            at: BASE_TS + i * 60,
            actor: None,
        })
        .unwrap();
    }
    drain_all(&mut app, &ctx);
    let log = app.session.receipt_log.get(&message_id(CHAT_JID, "mine-1")).unwrap();
    assert_eq!(log.len(), 32, "the log is capped");
    assert_eq!(
        log.first(),
        Some(&(ReceiptKind::Delivered, fmt_time(BASE_TS + 8 * 60), None)),
        "the oldest entries drain away"
    );
    assert_eq!(log.last(), Some(&(ReceiptKind::Delivered, fmt_time(BASE_TS + 39 * 60), None)));
}

/// The log's size cap drops the oldest histories
/// and keeps the recent ones.
#[test]
pub(super) fn receipt_log_cap_drops_oldest_and_keeps_recent() {
    let (mut app, _tx, _ctx, _cmd_rx) = live_app();
    for id in 0..4_100u64 {
        app.session.receipt_log.insert(id, vec![(ReceiptKind::Read, "09:05".to_owned(), None)]);
        app.session.receipt_log_order.push_back(id);
    }
    app.prune_receipt_log();
    assert_eq!(app.session.receipt_log.len(), 4_096);
    for dropped in 0..4u64 {
        assert!(!app.session.receipt_log.contains_key(&dropped), "oldest {dropped} dropped");
    }
    assert!(app.session.receipt_log.contains_key(&4), "the fifth history survives");
    assert!(app.session.receipt_log.contains_key(&4_099), "the newest history survives");
    // A stale slot in the order queue (a forgotten
    // message) does not stall or corrupt the prune.
    app.session.receipt_log_order.push_front(999_999);
    app.session.receipt_log.insert(500_000, vec![(ReceiptKind::Read, "09:06".to_owned(), None)]);
    app.session.receipt_log_order.push_back(500_000);
    app.prune_receipt_log();
    assert_eq!(app.session.receipt_log.len(), 4_096);
    assert!(app.session.receipt_log.contains_key(&500_000));
}

/// Incoming typing: a TypingReceived event marks the chat
/// (the conversation header and the chat list read the
/// mark's freshness, under six seconds), and the matching
/// stop event clears it, per chat.
#[test]
pub(super) fn typing_received_marks_and_clears_per_chat() {
    const OTHER_JID: &str = "6289999999999@s.whatsapp.net";
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let chat_id = jid_id(CHAT_JID);
    let other_id = jid_id(OTHER_JID);
    tx.send(BackendEvent::TypingReceived { chat_jid: CHAT_JID.to_owned(), typing: true }).unwrap();
    drain_all(&mut app, &ctx);
    assert!(
        app.session.live_typing.get(&chat_id).is_some_and(|at| at.elapsed().as_secs() < 6),
        "a fresh mark is what the header's typing label reads"
    );
    tx.send(BackendEvent::TypingReceived { chat_jid: OTHER_JID.to_owned(), typing: true }).unwrap();
    tx.send(BackendEvent::TypingReceived { chat_jid: CHAT_JID.to_owned(), typing: false }).unwrap();
    drain_all(&mut app, &ctx);
    assert!(!app.session.live_typing.contains_key(&chat_id), "the stop event clears the mark");
    assert!(app.session.live_typing.contains_key(&other_id), "the other chat keeps its own mark");
}

/// v1.6.8: the older-history state machine (design
/// standard section 22): firing anchors on the oldest
/// archived message and marks the chat fetching; a landed
/// page returns it to idle, the end of history latches it
/// exhausted, and a failure returns it to idle without
/// latching, so a later scroll can retry.
#[test]
pub(super) fn history_fetch_state_moves_with_the_outcome_events() {
    let (mut app, tx, ctx, cmd_rx) = live_app();
    tx.send(dm_upsert(CHAT_JID)).unwrap();
    tx.send(incoming("m2", BASE_TS + 200)).unwrap();
    tx.send(incoming("m1", BASE_TS + 100)).unwrap();
    drain_all(&mut app, &ctx);
    let id = jid_id(CHAT_JID);
    app.select_chat_now(id);
    while cmd_rx.try_recv().is_ok() {}
    app.request_older_page(id);
    {
        let session = app.session.live.as_ref().unwrap();
        assert_eq!(session.history.get(&id), Some(&HistoryFetch::Fetching));
        assert!(!session.history_armed.contains(&id), "firing disarms the trigger");
    }
    let mut fetch_cmd = None;
    while let Ok(cmd) = cmd_rx.try_recv() {
        if matches!(cmd, BackendCommand::FetchOlderMessages { .. }) {
            fetch_cmd = Some(cmd);
        }
    }
    match fetch_cmd {
        Some(BackendCommand::FetchOlderMessages {
            chat_jid,
            oldest_message_id,
            oldest_from_me,
            oldest_timestamp_ms,
        }) => {
            assert_eq!(chat_jid, CHAT_JID);
            assert_eq!(oldest_message_id, "m1", "the anchor is the oldest message on hand");
            assert!(!oldest_from_me);
            assert_eq!(oldest_timestamp_ms, (BASE_TS + 100) * 1000);
        }
        other => panic!("expected a fetch command, got {other:?}"),
    }
    // A page with more behind it: back to idle.
    tx.send(BackendEvent::HistoryPageFetched {
        chat_jid: CHAT_JID.to_owned(),
        added: 50,
        end_of_history: false,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert!(
        !app.session.live.as_ref().unwrap().history.contains_key(&id),
        "a landed page idles the chat"
    );
    // A failure: idle too, never latched, and surfaced
    // because the chat is the one on screen.
    app.request_older_page(id);
    tx.send(BackendEvent::HistoryFetchFailed {
        chat_jid: CHAT_JID.to_owned(),
        message: "no answer".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert!(
        !app.session.live.as_ref().unwrap().history.contains_key(&id),
        "a failure idles the chat"
    );
    assert_eq!(
        app.shell.notice.as_ref().map(|n| n.kind),
        Some(crate::state::NoticeKind::Error),
        "the failure is surfaced for the open chat"
    );
    // The end of history latches for the session.
    app.request_older_page(id);
    tx.send(BackendEvent::HistoryPageFetched {
        chat_jid: CHAT_JID.to_owned(),
        added: 0,
        end_of_history: true,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(
        app.session.live.as_ref().unwrap().history.get(&id),
        Some(&HistoryFetch::Exhausted),
        "the end of history latches"
    );
}

/// v1.6.8: a resolved number opens the person's chat (design standard section 23): a new person enters
/// through the upsert path and is selected; a person the roster already holds, under either address form, is selected as-is and never duplicated or renamed.
#[test]
pub(super) fn contact_resolved_opens_one_chat_per_person() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    tx.send(dm_upsert(CHAT_JID)).unwrap();
    drain_all(&mut app, &ctx);
    let dm_chat = |jid: &str, title: &str| LiveChat {
        jid: jid.to_owned(),
        title: title.to_owned(),
        kind: LiveChatKind::Dm,
        preview: String::new(),
        preview_sender: None,
        timestamp: 0,
        unread: 0,
        unread_reported: false,
        archived: false,
        locked: false,
        pinned: false,
        ephemeral_secs: 0,
        muted: false,
        mute_until: 0,
        parent_jid: None,
        is_parent: false,
        from_history: false,
    };
    app.panels.new_chat.open = true;
    // The lookup the resolution answers: the real flow always has the typed number in flight (set by start_new_chat_lookup) before a resolution can arrive, and the handler correlates the two.
    app.panels.new_chat.checking = Some("10000000007".to_owned());
    tx.send(BackendEvent::ContactResolved {
        chat: dm_chat("10000000007@s.whatsapp.net", "Emma Wilson"),
        alt_jid: None,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    let emma_id = jid_id("10000000007@s.whatsapp.net");
    assert_eq!(app.chatlist.selected_chat, emma_id, "the resolved chat opens");
    assert!(!app.panels.new_chat.open, "the dialog closes on resolution");
    assert_eq!(chat_of(&app, emma_id).title, "Emma Wilson");
    // The roster person, resolved under their other
    // address form: the existing chat is selected, no
    // second chat appears, its known title stands.
    app.panels.new_chat.open = true;
    app.panels.new_chat.checking = Some("10000000001".to_owned());
    tx.send(BackendEvent::ContactResolved {
        chat: dm_chat("10000000001@s.whatsapp.net", "+10000000001"),
        alt_jid: Some(CHAT_JID.to_owned()),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(app.chatlist.selected_chat, jid_id(CHAT_JID), "the roster chat opens");
    assert!(
        app.chatlist.chats.iter().all(|c| c.id != jid_id("10000000001@s.whatsapp.net")),
        "no duplicate chat for the same person"
    );
    assert_eq!(chat_of(&app, jid_id(CHAT_JID)).title, "Sender", "the known title stands");
}

/// v1.6.8: lookup outcomes move only the dialog state that
/// asked (section 23): not-found is recorded as its own
/// outcome, and a stale failure for a replaced input is
/// ignored.
#[test]
pub(super) fn lookup_outcomes_move_only_the_dialog_that_asked() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    app.panels.new_chat.open = true;
    app.panels.new_chat.phone = "999999999".to_owned();
    app.start_new_chat_lookup();
    assert_eq!(app.panels.new_chat.checking.as_deref(), Some("999999999"));
    tx.send(BackendEvent::ContactNotFound { phone: "999999999".to_owned() }).unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(app.panels.new_chat.not_found.as_deref(), Some("999999999"));
    assert!(app.panels.new_chat.checking.is_none());
    assert!(app.panels.new_chat.error.is_none(), "not found is not an error");
    app.panels.new_chat.phone = "10000000007".to_owned();
    app.start_new_chat_lookup();
    tx.send(BackendEvent::ContactLookupFailed {
        phone: "999999999".to_owned(),
        message: "stale".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert!(app.panels.new_chat.error.is_none(), "a stale outcome changes nothing");
    assert_eq!(app.panels.new_chat.checking.as_deref(), Some("10000000007"));
}

/// The dialpad's confirm path in live mode: a number
/// typed on the keypad (through the same press rule the
/// panel applies) that passes the seven-digit threshold
/// dispatches exactly one LookupContact with the number
/// as typed when the panel's start action runs, and the
/// lookup state lands on the dialog.
#[test]
pub(super) fn dialpad_typed_number_dispatches_the_lookup_in_live_mode() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    app.panels.new_chat.open = true;
    app.panels.new_chat.step = crate::state::NewChatStep::Dialpad;
    for key in ["+", "6", "2", "8", "1", "2", "3", "4", "5"] {
        crate::live::dialpad_press(&mut app.panels.new_chat.phone, key);
    }
    assert_eq!(app.panels.new_chat.phone, "+62812345");
    assert!(crate::live::dialpad_can_submit(&app.panels.new_chat.phone), "nine digits pass");
    app.do_new_contact_message();
    assert_eq!(app.panels.new_chat.checking.as_deref(), Some("+62812345"));
    match cmd_rx.try_recv() {
        Ok(BackendCommand::LookupContact { phone }) => {
            assert_eq!(phone, "+62812345");
        }
        other => panic!("the dialpad confirm dispatches one lookup, got {other:?}"),
    }
    assert!(cmd_rx.try_recv().is_err(), "exactly one command leaves");
}

/// The new-contact form's Save action dispatches exactly
/// one SaveContact with the names as collected, and the
/// landed save continues into the lookup that opens the
/// chat: the two backend steps read as the one action the
/// button promises.
#[test]
pub(super) fn new_contact_save_dispatches_then_saved_opens_the_chat() {
    let (mut app, tx, ctx, cmd_rx) = live_app();
    app.panels.new_chat.open = true;
    app.panels.new_chat.step = crate::state::NewChatStep::ContactForm;
    app.panels.new_chat.phone = "+1 (000) 000-0099".to_owned();
    app.panels.new_chat.first_name = "Nadia".to_owned();
    app.panels.new_chat.surname = "Rahman".to_owned();
    app.panels.new_chat.also_save = true;
    app.do_new_contact_save();
    match cmd_rx.try_recv() {
        Ok(BackendCommand::SaveContact {
            phone,
            full_name,
            first_name,
            save_on_primary,
            request_id,
        }) => {
            assert_eq!(phone, "+1 (000) 000-0099");
            assert_eq!(full_name, "Nadia Rahman");
            assert_eq!(first_name, "Nadia");
            assert!(save_on_primary);
            assert_eq!(request_id, 1, "the session's first save carries id 1");
        }
        other => panic!("expected a SaveContact, got {other:?}"),
    }
    assert_eq!(app.panels.new_chat.saving, Some(("+1 (000) 000-0099".to_owned(), 1)));
    assert!(cmd_rx.try_recv().is_err(), "nothing else leaves before the save answers");
    tx.send(BackendEvent::ContactSaved { phone: "+1 (000) 000-0099".to_owned(), request_id: 1 })
        .unwrap();
    drain_all(&mut app, &ctx);
    assert!(app.panels.new_chat.saving.is_none(), "the save flag clears");
    match cmd_rx.try_recv() {
        Ok(BackendCommand::LookupContact { phone }) => {
            assert_eq!(phone, "+1 (000) 000-0099");
        }
        other => panic!("expected the follow-up LookupContact, got {other:?}"),
    }
    assert_eq!(app.panels.new_chat.checking.as_deref(), Some("+1 (000) 000-0099"));
}

/// A backend crash between the save dispatch and its
/// answer releases the saving flag at the run boundary:
/// the restarted run's form must not sit on its saving
/// text forever, the draft stays for a manual retry,
/// and the write is not replayed (it may have landed).
#[test]
pub(super) fn a_contact_save_on_a_dead_run_releases_its_flag_at_the_boundary() {
    let (mut app, tx, ctx, cmd_rx) = live_app();
    app.panels.new_chat.open = true;
    app.panels.new_chat.step = crate::state::NewChatStep::ContactForm;
    app.panels.new_chat.phone = "+1 (000) 000-0099".to_owned();
    app.panels.new_chat.first_name = "Nadia".to_owned();
    app.panels.new_chat.surname = "Rahman".to_owned();
    app.panels.new_chat.also_save = true;
    app.do_new_contact_save();
    assert_eq!(
        app.panels.new_chat.saving,
        Some(("+1 (000) 000-0099".to_owned(), 1)),
        "control: the save is in flight"
    );
    assert!(
        matches!(cmd_rx.try_recv(), Ok(BackendCommand::SaveContact { .. })),
        "control: the save left before the crash"
    );
    tx.send(BackendEvent::Crashed { summary: "worker died".to_owned(), restarted: true }).unwrap();
    drain_all(&mut app, &ctx);
    assert!(app.panels.new_chat.saving.is_none(), "the saving flag releases with the dead run");
    assert_eq!(app.panels.new_chat.first_name, "Nadia", "the draft stays for a manual retry");
    while let Ok(cmd) = cmd_rx.try_recv() {
        assert!(
            !matches!(cmd, BackendCommand::SaveContact { .. }),
            "the save is not replayed after the restart"
        );
    }
}

/// The form's Message action starts the chat through the
/// lookup alone: no save leaves, even with the name
/// fields filled.
#[test]
pub(super) fn new_contact_message_looks_up_without_saving() {
    let (mut app, _tx, _ctx, cmd_rx) = live_app();
    app.panels.new_chat.open = true;
    app.panels.new_chat.step = crate::state::NewChatStep::ContactForm;
    app.panels.new_chat.phone = "10000000099".to_owned();
    app.panels.new_chat.first_name = "Nadia".to_owned();
    app.do_new_contact_message();
    match cmd_rx.try_recv() {
        Ok(BackendCommand::LookupContact { phone }) => {
            assert_eq!(phone, "10000000099");
        }
        other => panic!("expected a LookupContact, got {other:?}"),
    }
    assert!(cmd_rx.try_recv().is_err(), "no save follows a Message");
    assert!(app.panels.new_chat.saving.is_none());
}

/// A failed save stays in the form with its reason, and
/// only the form's own outstanding save can fail it: a
/// stale failure for a replaced input changes nothing. A
/// save with no first name never leaves at all.
#[test]
pub(super) fn new_contact_save_failure_stays_in_the_form() {
    let (mut app, tx, ctx, cmd_rx) = live_app();
    app.panels.new_chat.open = true;
    app.panels.new_chat.step = crate::state::NewChatStep::ContactForm;
    app.panels.new_chat.phone = "10000000099".to_owned();
    // No first name yet: the save refuses locally.
    app.do_new_contact_save();
    assert!(cmd_rx.try_recv().is_err(), "a nameless save never leaves");
    assert!(app.panels.new_chat.save_error.is_some(), "the refusal says why");
    app.panels.new_chat.first_name = "Nadia".to_owned();
    app.do_new_contact_save();
    assert!(matches!(cmd_rx.try_recv(), Ok(BackendCommand::SaveContact { .. })));
    assert_eq!(app.panels.new_chat.saving, Some(("10000000099".to_owned(), 1)));
    // A failure for another number is not this form's.
    tx.send(BackendEvent::ContactSaveFailed {
        phone: "10000000007".to_owned(),
        message: "stale".to_owned(),
        request_id: 1,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(app.panels.new_chat.saving, Some(("10000000099".to_owned(), 1)));
    assert!(app.panels.new_chat.save_error.is_none(), "a stale failure changes nothing");
    // Neither is a failure for the same number under a
    // different request id (a late answer to an earlier,
    // abandoned save of the same number).
    tx.send(BackendEvent::ContactSaveFailed {
        phone: "10000000099".to_owned(),
        message: "stale".to_owned(),
        request_id: 99,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(app.panels.new_chat.saving, Some(("10000000099".to_owned(), 1)));
    assert!(app.panels.new_chat.save_error.is_none(), "a stale failure changes nothing");
    tx.send(BackendEvent::ContactSaveFailed {
        phone: "10000000099".to_owned(),
        message: "the server refused".to_owned(),
        request_id: 1,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert!(app.panels.new_chat.saving.is_none());
    assert_eq!(app.panels.new_chat.save_error.as_deref(), Some("the server refused"));
    assert!(app.panels.new_chat.open, "the form stays open on a failed save");
    assert_eq!(app.panels.new_chat.step, crate::state::NewChatStep::ContactForm);
    assert!(app.panels.new_chat.checking.is_none(), "no lookup follows a failed save");
}

/// v1.6.8: our own group picture write reconciles through
/// the avatar pipeline (section 23): the change event
/// drops every cached form of the picture, and a failure
/// surfaces as an error notice in the backend's words.
#[test]
pub(super) fn group_picture_events_invalidate_and_report() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    tx.send(BackendEvent::AvatarBytes {
        jid: CHAT_JID.to_owned(),
        picture_id: Some("pic-1".to_owned()),
        bytes: png_bytes(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert!(app.session.live.as_ref().unwrap().avatar_bytes.contains_key(CHAT_JID));
    tx.send(BackendEvent::GroupPictureChanged { chat_jid: CHAT_JID.to_owned() }).unwrap();
    drain_all(&mut app, &ctx);
    {
        let session = app.session.live.as_ref().unwrap();
        assert!(!session.avatar_bytes.contains_key(CHAT_JID), "the cached picture drops");
        assert!(
            session.store.as_ref().unwrap().avatar(CHAT_JID).unwrap().is_none(),
            "and its archive row"
        );
    }
    assert_eq!(
        app.shell.notice.as_ref().map(|n| n.kind),
        Some(crate::state::NoticeKind::Info),
        "the landed write confirms"
    );
    tx.send(BackendEvent::GroupPictureFailed {
        chat_jid: CHAT_JID.to_owned(),
        message: "refused".to_owned(),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    let notice = app.shell.notice.as_ref().expect("the failure surfaces");
    assert_eq!(notice.kind, crate::state::NoticeKind::Error);
    assert_eq!(notice.text, "refused");
}

pub(super) fn dm_upsert(jid: &str) -> BackendEvent {
    BackendEvent::ChatUpsert(LiveChat {
        jid: jid.to_owned(),
        title: "Sender".to_owned(),
        kind: LiveChatKind::Dm,
        preview: "hello".to_owned(),
        preview_sender: None,
        timestamp: BASE_TS,
        unread: 0,
        unread_reported: false,
        archived: false,
        locked: false,
        pinned: false,
        ephemeral_secs: 0,
        muted: false,
        mute_until: 0,
        parent_jid: None,
        is_parent: false,
        from_history: false,
    })
}

pub(super) fn chat_of(app: &App, id: u64) -> Chat {
    app.chatlist.chats.iter().find(|c| c.id == id).expect("the chat exists").clone()
}

/// The live conversion must not invent a header
/// line. Every live kind converts with an empty subtitle;
/// the header derives its line from live state instead.
#[test]
pub(super) fn live_conversion_carries_no_subtitle() {
    for kind in [LiveChatKind::Dm, LiveChatKind::Group, LiveChatKind::Channel] {
        let chat = to_chat(&LiveChat {
            jid: CHAT_JID.to_owned(),
            title: "Sender".to_owned(),
            kind,
            preview: String::new(),
            preview_sender: None,
            timestamp: BASE_TS,
            unread: 0,
            unread_reported: false,
            archived: false,
            locked: false,
            pinned: false,
            ephemeral_secs: 0,
            muted: false,
            mute_until: 0,
            parent_jid: None,
            is_parent: false,
            from_history: false,
        });
        assert!(chat.subtitle.is_empty(), "{kind:?} carries no invented subtitle");
    }
}

/// Opening a DM subscribes to the contact's
/// presence, and the backend's reports drive the header
/// line: online, then a last seen carrying the real
/// instant, then nothing when last seen is hidden.
#[test]
pub(super) fn presence_watch_subscribes_and_reports_drive_the_header_line() {
    let (mut app, tx, ctx, cmd_rx) = live_app();
    tx.send(dm_upsert(CHAT_JID)).unwrap();
    drain_all(&mut app, &ctx);
    let chat_id = jid_id(CHAT_JID);
    app.chatlist.selected_chat = chat_id;
    app.poll_backend(&ctx);
    assert_eq!(
        cmd_rx.try_recv(),
        Ok(BackendCommand::SetPresenceSubscription {
            chat_jid: CHAT_JID.to_owned(),
            subscribed: true,
        }),
        "opening the DM subscribes to the contact's presence"
    );
    let chat = chat_of(&app, chat_id);
    assert_eq!(app.header_subtitle(&chat), "", "nothing shows before the first report");

    tx.send(BackendEvent::PresenceReceived {
        chat_jid: CHAT_JID.to_owned(),
        online: true,
        last_seen: None,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(app.header_subtitle(&chat), "online");

    // Offline, last seen at 01:00 today (UTC, the grid the
    // app's clock labels use): the line names that instant.
    let now = i64::try_from(crate::state::now_unix()).unwrap();
    let seen = now.div_euclid(86_400) * 86_400 + 3_600;
    tx.send(BackendEvent::PresenceReceived {
        chat_jid: CHAT_JID.to_owned(),
        online: false,
        last_seen: Some(seen),
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(
        app.header_subtitle(&chat),
        format!("last seen today at {}", fmt_time(seen)),
        "the last-seen line carries the reported instant"
    );

    // Offline with the last seen hidden by the contact's
    // privacy settings: there is nothing truthful to show.
    tx.send(BackendEvent::PresenceReceived {
        chat_jid: CHAT_JID.to_owned(),
        online: false,
        last_seen: None,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(app.header_subtitle(&chat), "");
}

/// The watch follows the open chat. Leaving a
/// chat unsubscribes it and drops its reported presence, so
/// an "online" nobody is receiving updates for can never
/// linger.
#[test]
pub(super) fn presence_watch_follows_the_open_chat_and_drops_stale_state() {
    const OTHER_JID: &str = "6289999999999@s.whatsapp.net";
    let (mut app, tx, ctx, cmd_rx) = live_app();
    tx.send(dm_upsert(CHAT_JID)).unwrap();
    tx.send(dm_upsert(OTHER_JID)).unwrap();
    drain_all(&mut app, &ctx);
    let first = jid_id(CHAT_JID);
    let second = jid_id(OTHER_JID);
    app.chatlist.selected_chat = first;
    app.poll_backend(&ctx);
    assert_eq!(
        cmd_rx.try_recv(),
        Ok(BackendCommand::SetPresenceSubscription {
            chat_jid: CHAT_JID.to_owned(),
            subscribed: true,
        })
    );
    tx.send(BackendEvent::PresenceReceived {
        chat_jid: CHAT_JID.to_owned(),
        online: true,
        last_seen: None,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    let first_chat = chat_of(&app, first);
    assert_eq!(app.header_subtitle(&first_chat), "online");

    app.chatlist.selected_chat = second;
    app.poll_backend(&ctx);
    assert_eq!(
        cmd_rx.try_recv(),
        Ok(BackendCommand::SetPresenceSubscription {
            chat_jid: CHAT_JID.to_owned(),
            subscribed: false,
        }),
        "leaving the chat unsubscribes it"
    );
    assert_eq!(
        cmd_rx.try_recv(),
        Ok(BackendCommand::SetPresenceSubscription {
            chat_jid: OTHER_JID.to_owned(),
            subscribed: true,
        }),
        "the newly open chat is subscribed instead"
    );
    assert_eq!(app.header_subtitle(&first_chat), "", "the left chat's presence is dropped");
    assert!(!app.session.live_presence.contains_key(&first));

    // A late report for the chat nobody watches anymore is
    // not stored either.
    tx.send(BackendEvent::PresenceReceived {
        chat_jid: CHAT_JID.to_owned(),
        online: true,
        last_seen: None,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert!(!app.session.live_presence.contains_key(&first), "unwatched reports are not stored");
}

/// Losing the connection drops reported presence.
/// An "online" the feed can no longer back must not survive
/// the outage on screen.
#[test]
pub(super) fn connection_loss_drops_reported_presence() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    tx.send(dm_upsert(CHAT_JID)).unwrap();
    drain_all(&mut app, &ctx);
    let chat_id = jid_id(CHAT_JID);
    app.chatlist.selected_chat = chat_id;
    app.poll_backend(&ctx);
    tx.send(BackendEvent::PresenceReceived {
        chat_jid: CHAT_JID.to_owned(),
        online: true,
        last_seen: None,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    let chat = chat_of(&app, chat_id);
    assert_eq!(app.header_subtitle(&chat), "online");
    tx.send(BackendEvent::ConnectionLost { reason: "test outage".to_owned() }).unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(app.header_subtitle(&chat), "", "presence does not outlive its connection");
    assert!(app.session.live_presence.is_empty());
}

/// A live group's header line is the real member
/// count from the fetched member list. Opening the group
/// asks for the list once; before it arrives the line is
/// empty.
#[test]
pub(super) fn group_header_line_counts_the_fetched_members() {
    const GROUP_JID: &str = "120207777777777777@g.us";
    let (mut app, tx, ctx, cmd_rx) = live_app();
    tx.send(BackendEvent::ChatUpsert(LiveChat {
        jid: GROUP_JID.to_owned(),
        title: "Group".to_owned(),
        kind: LiveChatKind::Group,
        preview: String::new(),
        preview_sender: None,
        timestamp: BASE_TS,
        unread: 0,
        unread_reported: false,
        archived: false,
        locked: false,
        pinned: false,
        ephemeral_secs: 0,
        muted: false,
        mute_until: 0,
        parent_jid: None,
        is_parent: false,
        from_history: false,
    }))
    .unwrap();
    drain_all(&mut app, &ctx);
    let group_id = jid_id(GROUP_JID);
    app.chatlist.selected_chat = group_id;
    app.poll_backend(&ctx);
    assert_eq!(
        cmd_rx.try_recv(),
        Ok(BackendCommand::FetchGroupMembers { chat_jid: GROUP_JID.to_owned() }),
        "opening the group asks for its member list"
    );
    let chat = chat_of(&app, group_id);
    assert_eq!(app.header_subtitle(&chat), "", "no count before the list arrives");
    tx.send(BackendEvent::GroupMembers {
        chat_jid: GROUP_JID.to_owned(),
        members: vec![
            ("6281111111111@s.whatsapp.net".to_owned(), "Alice Johnson".to_owned(), true, None),
            ("6282222222222@s.whatsapp.net".to_owned(), "Bob Carter".to_owned(), false, None),
            ("6283333333333@s.whatsapp.net".to_owned(), "Carol Danvers".to_owned(), false, None),
        ],
        own_admin: false,
        own_label: None,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(app.header_subtitle(&chat), "3 members");
}

/// The last-seen label names today and yesterday
/// with their word and older reports with the full date,
/// always with the report's own clock time.
#[test]
pub(super) fn last_seen_label_names_today_yesterday_and_older_days() {
    let now = i64::try_from(crate::state::now_unix()).unwrap();
    let day_start = now.div_euclid(86_400) * 86_400;
    let today = day_start + 3_600;
    assert_eq!(last_seen_label(today), format!("last seen today at {}", fmt_time(today)));
    let yesterday = day_start - 3_600;
    assert_eq!(
        last_seen_label(yesterday),
        format!("last seen yesterday at {}", fmt_time(yesterday))
    );
    let older = day_start - 3 * 86_400 + 3_600;
    assert_eq!(
        last_seen_label(older),
        format!("last seen {} at {}", fmt_day(older), fmt_time(older))
    );
}

/// The notification flood scenario: on a real (non-fake)
/// session, a message stamped before the connection came up
/// is offline catch-up and must not queue an OS notification,
/// while a message stamped after it is live and must. Both
/// still land in the chat and raise the unread badge: only
/// the popup is gated.
#[test]
pub(super) fn history_catch_up_queues_no_notification_but_live_does() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    // The harness session runs the fake backend, whose
    // scripted clock exempts it from the history gate; this
    // test exercises the real-backend path.
    app.session.live.as_mut().unwrap().fake = false;
    app.chatlist.selected_chat = jid_id(CHAT_JID);
    tx.send(BackendEvent::Connected { account: "Test account".to_owned() }).unwrap();
    drain_all(&mut app, &ctx);
    assert!(
        app.session.live.as_ref().unwrap().connected_at.is_some(),
        "the connect stamps the session clock"
    );

    let now = i64::try_from(crate::state::now_unix()).unwrap();
    tx.send(incoming("weekend-1", now - 7_200)).unwrap();
    tx.send(incoming("fresh-1", now + 120)).unwrap();
    drain_all(&mut app, &ctx);

    assert_eq!(stored_messages(&app).len(), 2, "history still lands in the chat");
    let chat = app.chatlist.chats.iter().find(|c| c.id == jid_id(CHAT_JID)).unwrap();
    assert_eq!(chat.unread, 2, "the badge counts history too");
    assert_eq!(app.session.pending_notifications.len(), 1, "only the live message queues a popup");
    assert_eq!(app.session.pending_notifications[0].body, "message fresh-1");
}

/// WhatsApp's archived rule: a message landing in a chat
/// that stays archived (keep-archived on, the default)
/// still queues its request, but the popup plan fires
/// nothing for it. The one exception WhatsApp keeps, a
/// group message that mentions the account holder, still
/// plans a popup.
#[test]
pub(super) fn archived_chat_plans_no_popup_but_a_mention_does() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    let settings =
        crate::notify::NotifySettings { messages: true, groups: true, sound: false, preview: true };
    // A direct chat, archived after its first message.
    tx.send(incoming("a-1", BASE_TS)).unwrap();
    drain_all(&mut app, &ctx);
    let chat_id = jid_id(CHAT_JID);
    assert_eq!(app.session.pending_notifications.len(), 1, "the unarchived arrival queues");
    app.session.pending_notifications.clear();
    app.chatlist.chats.iter_mut().find(|c| c.id == chat_id).unwrap().archived = true;
    tx.send(incoming("a-2", BASE_TS + 60)).unwrap();
    drain_all(&mut app, &ctx);
    assert_eq!(app.session.pending_notifications.len(), 1, "the archived arrival still queues");
    assert!(
        crate::notify::plan_popups(settings, &app.session.pending_notifications, None).is_empty(),
        "but a chat that stays archived plans no popup"
    );

    // A group, archived the same way: a plain message
    // stays silent, a mention of the account holder does
    // not.
    let group_msg = |id: &str, body: &str, ts: i64| {
        LiveMessage::text(
            id,
            GROUP_JID,
            Some("Alice Johnson".to_owned()),
            body.to_owned(),
            ts,
            false,
        )
    };
    tx.send(BackendEvent::MessageUpsert(group_msg("g-1", "hello everyone", BASE_TS))).unwrap();
    drain_all(&mut app, &ctx);
    let group_id = jid_id(GROUP_JID);
    app.session.pending_notifications.clear();
    app.chatlist.chats.iter_mut().find(|c| c.id == group_id).unwrap().archived = true;
    tx.send(BackendEvent::MessageUpsert(group_msg("g-2", "any news?", BASE_TS + 60))).unwrap();
    let mut mention = group_msg("g-3", "ping", BASE_TS + 120);
    mention.mentions = vec![backend::fake::FAKE_OWN_JID.to_owned()];
    tx.send(BackendEvent::MessageUpsert(mention)).unwrap();
    drain_all(&mut app, &ctx);
    let popups = crate::notify::plan_popups(settings, &app.session.pending_notifications, None);
    assert_eq!(popups.len(), 1, "only the mention plans a popup: {popups:?}");
}

/// Privacy finding D5: member and join-request rows lead
/// with a name, never the raw phone number or the full JID.
/// The backend leaves the name empty when the server
/// rendered none; resolution falls back to names the session
/// already knows (a 1:1 chat's title, a message sender's
/// push name) and finally to a masked identifier.
const GROUP_JID: &str = "120207777777777777@g.us";
const ALICE_JID: &str = "6281111111111@s.whatsapp.net";
const BOB_JID: &str = "6282222222222@s.whatsapp.net";
const CAROL_JID: &str = "6283333333333@s.whatsapp.net";
const STRANGER_JID: &str = "6284444444444@s.whatsapp.net";
const LID_JID: &str = "555555555555555@lid";

/// Alice has a 1:1 chat (its title is her push name) and Bob
/// has spoken in the group (his push name rides his message).
pub(super) fn seed_named_people(
    app: &mut App,
    tx: &std::sync::mpsc::Sender<BackendEvent>,
    ctx: &egui::Context,
) {
    tx.send(BackendEvent::ChatUpsert(LiveChat {
        jid: ALICE_JID.to_owned(),
        title: "Alice Johnson".to_owned(),
        kind: LiveChatKind::Dm,
        preview: "hi".to_owned(),
        preview_sender: None,
        timestamp: BASE_TS,
        unread: 0,
        unread_reported: false,
        archived: false,
        locked: false,
        pinned: false,
        ephemeral_secs: 0,
        muted: false,
        mute_until: 0,
        parent_jid: None,
        is_parent: false,
        from_history: false,
    }))
    .unwrap();
    let mut bob_msg = LiveMessage::text(
        "bob-1",
        GROUP_JID,
        Some("Bob Carter".to_owned()),
        "hello group".to_owned(),
        BASE_TS,
        false,
    );
    bob_msg.sender_jid = Some(BOB_JID.to_owned());
    tx.send(BackendEvent::MessageUpsert(bob_msg)).unwrap();
    drain_all(app, ctx);
}

#[test]
pub(super) fn member_rows_lead_with_names_and_mask_the_unknown() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    seed_named_people(&mut app, &tx, &ctx);
    tx.send(BackendEvent::GroupMembers {
        chat_jid: GROUP_JID.to_owned(),
        members: vec![
            (ALICE_JID.to_owned(), String::new(), false, None),
            (BOB_JID.to_owned(), String::new(), true, None),
            (CAROL_JID.to_owned(), "Carol Danvers".to_owned(), false, Some("Design".to_owned())),
            (STRANGER_JID.to_owned(), String::new(), false, None),
            (LID_JID.to_owned(), String::new(), false, None),
        ],
        own_admin: false,
        own_label: None,
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    let rows =
        app.panels.groups.live_members.get(&jid_id(GROUP_JID)).expect("the member rows are stored");
    assert_eq!(rows.len(), 5);
    // Resolved from the 1:1 chat title; the number is only
    // the secondary line under a real name.
    assert_eq!(rows[0].label, "Alice Johnson");
    assert_eq!(rows[0].detail.as_deref(), Some("+6281111111111"));
    assert!(!rows[0].admin);
    // Resolved from the push name on his group message; the
    // admin flag survives resolution.
    assert_eq!(rows[1].label, "Bob Carter");
    assert_eq!(rows[1].detail.as_deref(), Some("+6282222222222"));
    assert!(rows[1].admin);
    // The name the server rendered is carried through.
    assert_eq!(rows[2].label, "Carol Danvers");
    assert_eq!(rows[2].detail.as_deref(), Some("+6283333333333"));
    // Carol's member label rides her row; the
    // others have none.
    assert_eq!(rows[2].member_label.as_deref(), Some("Design"));
    assert_eq!(rows[0].member_label, None);
    // Unknown but number-addressed: the full formatted
    // number, the label the official client gives an
    // unsaved contact, and no second number line beneath
    // it.
    assert_eq!(rows[3].label, "+6284444444444");
    assert_eq!(rows[3].detail, None);
    // LID-addressed and unknown: masked without a plus, and
    // no number line at all.
    assert_eq!(rows[4].label, "555 ••• 5555");
    assert_eq!(rows[4].detail, None);
    for row in rows {
        assert!(!row.label.contains('@'), "no label is a JID: {}", row.label);
        assert_ne!(row.address, row.label, "the address is never the label");
    }
}

#[test]
pub(super) fn join_request_rows_use_the_same_label_rule() {
    let (mut app, tx, ctx, _cmd_rx) = live_app();
    seed_named_people(&mut app, &tx, &ctx);
    tx.send(BackendEvent::JoinRequests {
        chat_jid: GROUP_JID.to_owned(),
        requests: vec![
            (BOB_JID.to_owned(), String::new()),
            (STRANGER_JID.to_owned(), String::new()),
        ],
    })
    .unwrap();
    drain_all(&mut app, &ctx);
    let (_, rows) = app.panels.groups.join_requests.as_ref().expect("the requests are stored");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].1, "Bob Carter", "a requester who has spoken resolves to his name");
    assert_eq!(rows[1].1, "+6284444444444", "an unknown requester shows the full number");
    for (_, label) in rows {
        assert!(!label.contains('@'), "no request label is a JID: {label}");
    }
    // The JID survives as the review command's target.
    assert_eq!(rows[1].0, STRANGER_JID);
}

#[test]
pub(super) fn masked_identifier_strips_a_device_suffix() {
    assert_eq!(
        masked_identifier("6281234567890:21@s.whatsapp.net"),
        "+628 \u{2022}\u{2022}\u{2022} 7890"
    );
}

#[test]
pub(super) fn masked_identifier_never_shows_a_full_number_or_jid() {
    assert_eq!(masked_identifier("6281234567890@s.whatsapp.net"), "+628 ••• 7890");
    assert_eq!(masked_identifier("123456789012345@lid"), "123 ••• 2345");
    // Not phone-like: returned as the bare user part.
    assert_eq!(masked_identifier("12345@s.whatsapp.net"), "12345");
    let masked = masked_identifier(STRANGER_JID);
    assert!(!masked.contains("6284444444444"));
    assert!(!masked.contains('@'));
}

#[test]
pub(super) fn person_label_prefers_backend_then_known_then_masked() {
    let known = HashMap::from([(BOB_JID.to_owned(), "Bob Carter".to_owned())]);
    assert_eq!(
        resolve_person_label("Server Name", BOB_JID, &known),
        ("Server Name".to_owned(), true),
        "the carried name wins"
    );
    assert_eq!(
        resolve_person_label("", BOB_JID, &known),
        ("Bob Carter".to_owned(), true),
        "a known name fills an empty one"
    );
    assert_eq!(
        resolve_person_label("  ", STRANGER_JID, &known),
        ("+6284444444444".to_owned(), false),
        "nothing known means the full number for a number-addressed person"
    );
    assert_eq!(
        resolve_person_label("  ", LID_JID, &known),
        ("555 ••• 5555".to_owned(), false),
        "a LID with nothing known keeps the masked identifier"
    );
    // The detail line follows the label kind and the
    // address form.
    assert_eq!(member_detail(BOB_JID, true).as_deref(), Some("+6282222222222"));
    assert_eq!(member_detail(BOB_JID, false), None, "no detail line under a number label");
    assert_eq!(member_detail(LID_JID, true), None, "no number for a LID row");
}

#[test]
pub(super) fn server_masked_phone_is_an_unresolved_placeholder() {
    // The shape the owner saw as a chat title: country code
    // and last two digits visible, every middle digit one
    // mask glyph. Both glyph spellings count, and the shape
    // is a healable placeholder, never a name.
    for masked in [
        "+62\u{2219}\u{2219}\u{2219}\u{2219}\u{2219}\u{2219}\u{2219}\u{2219}\u{2219}49",
        "+62\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}49",
    ] {
        assert!(is_server_masked_phone(masked), "recognised: {masked}");
        assert!(is_unresolved_identifier(masked), "healable: {masked}");
        assert_eq!(
            resolve_person_label(masked, STRANGER_JID, &HashMap::new()),
            ("+6284444444444".to_owned(), false),
            "a server-masked carried name is not a name: {masked}"
        );
    }
    assert!(!is_server_masked_phone("Maulana - IF'26"));
    assert!(!is_server_masked_phone("+6284444444444"), "a full number is not a mask");
    assert!(!is_unresolved_identifier("Deja Astana T_11261069"));
}

#[path = "../community_query_tests.rs"]
mod community_query_tests;
