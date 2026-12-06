//! Session start and the archive load: starting fresh or live, polling the deferred archive load and the staged snapshot apply. Split out of `session.rs` under the module fences successor-swap pattern (see MODULES.md).

use super::*;

impl crate::state::App {
    /// Start fresh after an unlock failure: the recovery the
    /// connect screen's failed-start panel offers once the user
    /// confirms (see `UiConfirm::StartFresh`). The stranded
    /// databases and key file are set aside into a backup
    /// folder, then a normal live start runs: with nothing left
    /// that a key must unlock, it mints a fresh key and links
    /// from zero. When the move itself fails, the failure is
    /// reported as a notice and the start error stays, so the
    /// panel keeps telling the truth about where things stand.
    pub(crate) fn start_fresh(&mut self, ctx: &egui::Context) {
        let data_dir = backend::data_dir();
        match move_stranded_data_aside(&data_dir) {
            Ok(_) => {
                self.session.live_start_error = None;
                self.shell.notice = None;
                self.start_live(ctx, false, false);
            }
            Err(e) => {
                self.shell.notice = Some(Notice::info(format!(
                    "whatNext could not set the old data aside, so nothing was changed. {e}"
                )));
            }
        }
    }

    /// Starts live mode: opens the archive, spawns the supervised
    /// backend, and kicks off the link flow. The archive itself
    /// is NOT loaded here: its read (every message of every
    /// chat) is the one proven structural startup cost, so it
    /// runs on a worker behind the first paint and
    /// lands through [`App::poll_archive_load`]; the first paint
    /// and the link flow never wait for it. Called from
    /// `App::new` for `--live`, and from the account modal's
    /// "Add account" for the in-app path.
    pub(crate) fn start_live(&mut self, ctx: &egui::Context, fake: bool, fake_auto: bool) {
        if self.session.live.is_some() {
            return;
        }
        let data_dir = backend::data_dir();
        // Both local databases are encrypted under one key from
        // the app key file (SEC-F01; see store::dbkey). Without the key neither can
        // open, and a real start does not try: it fails closed
        // before anything is spawned or opened, leaving the app
        // untouched so the user can retry.
        let key_result = store::load_or_create_key(&data_dir);
        let db_key = match key_decision(&key_result, fake) {
            KeyDecision::Run(key) => key,
            KeyDecision::Abort(message) => {
                // Recorded as state, not only as a notice: the
                // connect screen must present this failure instead
                // of a pairing surface for as long as no session
                // exists (the notice banner alone can be dismissed,
                // and the screen behind it must not fall through
                // to a demo QR with a waiting-for-scan status).
                self.session.live_start_error = Some(message.clone());
                self.shell.notice = Some(Notice::error(message));
                return;
            }
        };
        let archive = match &key_result {
            Ok(key) => store::Store::open(&data_dir.join("archive.db"), key),
            Err(e) => Err(store::StoreError::Io(std::io::Error::other(e.to_string()))),
        };
        if archive.is_ok() {
            crate::profiling::mark("live_store_open");
        }
        // The archive holds the user's chat history; keep it
        // owner-only.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(
                data_dir.join("archive.db"),
                std::fs::Permissions::from_mode(0o600),
            );
        }
        let (store_opt, archive_note) = match archive {
            Ok(s) => (Some(s), None),
            Err(e) => (None, Some(format!("Chat archive unavailable: {e}"))),
        };
        if store_opt.is_some() {
            // The store is about to go to the archive-load worker; keep its
            // reopen coordinates so a load failure can open a fresh store on
            // the same file instead of leaving the session without one
            if let Ok(key) = &key_result {
                self.session.archive_reopen = Some((data_dir.join("archive.db"), *key));
            }
        }
        if let Some(store) = &store_opt {
            // The blocked set's persisted home is this encrypted archive. A
            // set already stored here is the last known truth and replaces whatever
            // the settings file's legacy copy said. With nothing
            // stored yet, a non-empty legacy copy (loaded from
            // settings.json at startup) migrates in, so blocks
            // made under an older build survive the move; from
            // here on the settings file never carries the set
            // again (settings_json omits it).
            match store.blocked_chats() {
                Ok(Some(ids)) => {
                    self.session.blocked_chats = ids.into_iter().collect();
                }
                Ok(None) if !self.session.blocked_chats.is_empty() => {
                    let mut ids: Vec<u64> = self.session.blocked_chats.iter().copied().collect();
                    ids.sort_unstable();
                    let _ = store.set_blocked_chats(&ids);
                }
                _ => {}
            }
            // The label and quick-reply sets' persisted home is
            // the same archive: the stored sets are the launch
            // seed the backend's sync events then correct.
            self.load_business_archive(store);
        }
        let repaint_ctx = ctx.clone();
        // The wake is visibility-aware: while the
        // window is hidden, a backend event does not need a
        // frame now, it needs the state applied by the next
        // one, so routine events ask for a delayed repaint
        // instead of an immediate one and a hidden window
        // stops burning frames on sync traffic. When the
        // window comes back, egui's own visibility change
        // raises a frame at once, so nothing waits for the
        // delay. An unknown visibility (no frame has reported
        // yet) defaults to visible, today's behavior.
        let wake: backend::WakeFn = std::sync::Arc::new(move || {
            if WINDOW_VISIBLE.load(std::sync::atomic::Ordering::Relaxed) {
                repaint_ctx.request_repaint();
            } else {
                repaint_ctx.request_repaint_after(std::time::Duration::from_secs(3));
            }
        });
        let config = BackendConfig { data_dir, account_id: "default".to_owned(), db_key };
        // The stored-session probe for the first paint: read
        // before the backend spawns, while the
        // answer still describes what the previous run left
        // behind. It only chooses the startup gate; the
        // backend's outcome events arbitrate the restore.
        self.session.stored_session = backend::stored_session_exists(&config);
        // Convert a plaintext session store left by an older
        // build before the backend opens it with the key. A
        // failure is kept and posted as an error once the
        // session exists, because a
        // store that could not be converted will fail the
        // backend's open too, and the user should see why.
        let conversion_error = if fake {
            None
        } else {
            store::encrypt_file_in_place(&config.session_db_path(), &config.db_key).err()
        };
        let channels = if fake {
            // The factory must build a fresh backend per (re)start.
            spawn_backend(
                move || {
                    Box::new(if fake_auto { FakeBackend::demo() } else { FakeBackend::waiting() })
                        as Box<dyn Backend>
                },
                config,
                wake,
            )
        } else {
            spawn_backend(|| Box::new(WhatsappBackend) as Box<dyn Backend>, config, wake)
        };
        let session = fresh_live_session(channels, fake);
        // Live mode never shows demo data: start from empty
        // and fill from the archive when its load lands.
        self.chatlist.chats = Vec::new();
        self.session.live = Some(session);
        // The pair-code shown latch is app level, so it is
        // reset here at session birth: every new
        // session starts on the number form, never on the
        // empty waiting tiles a previous session left behind.
        self.session.pair_code_shown = false;
        self.session.live_start_error = None;
        self.session.logged_out = false;
        if let Some(e) = conversion_error {
            self.shell.notice = Some(Notice::error(format!(
                "whatNext could not convert the stored session to its encrypted form: {e}"
            )));
        }
        if let Some(note) = archive_note {
            // An archive that failed to open is an error state,
            // not a footnote: the session is running without
            // its history and every archive write is being
            // skipped, so the failure is recorded as start
            // state (which the connect screen presents) and
            // posted as an error, never an info note.
            self.session.live_start_error = Some(note.clone());
            self.shell.notice = Some(Notice::error(note));
        }
        self.session.live_mode = true;
        // A new session never inherits a recording: cancel any
        // take in progress outright. A take recorded before
        // this session must not be sendable inside it.
        self.cancel_recording();
        // The link flow starts now, in parallel with the
        // archive load, instead of waiting behind it as it used
        // to: restoring a session should not cost the archive's
        // whole read before the backend even begins to connect.
        self.send_backend(BackendCommand::ConnectQr);
        if fake {
            self.trace_fake_script();
        }
        // The archive load itself: the
        // store goes to a worker thread, which reads the whole
        // archive into a snapshot and sends it back with the
        // store (see load_archive_snapshot). The session's
        // store slot stays empty until the snapshot lands, and
        // poll_backend holds event application meanwhile, so
        // nothing can write to or read from a half-loaded
        // archive. With no store (the archive failed to open)
        // there is nothing to load and no worker runs.
        if let Some(store) = store_opt {
            let (tx, rx) = std::sync::mpsc::channel();
            let wake_ctx = ctx.clone();
            self.session.archive_load_gen += 1;
            self.session.archive_load = Some(PendingArchiveLoad {
                rx,
                gen: self.session.archive_load_gen,
                started: std::time::Instant::now(),
            });
            let spawned = std::thread::Builder::new()
                .name("whatNext-archive-load".to_owned())
                .spawn(move || {
                    let _ = tx.send(load_archive_snapshot(store));
                    // Wake the UI so the snapshot applies on the
                    // next frame even when nothing else is asking
                    // for a repaint.
                    wake_ctx.request_repaint();
                });
            if spawned.is_err() {
                // The worker could not start and the store went
                // with it: fail the load into the same
                // archive-unavailable state as every other load
                // failure, rather than leaving a pending load
                // that can never land.
                self.session.archive_load = None;
                self.fail_archive_load("the archive load worker could not start");
            }
        }
    }

    /// Applies the deferred archive load when its snapshot
    /// lands, and fails it honestly when it never does. Called
    /// at the top of `poll_backend`, before any event is
    /// applied: while a load is in flight event application
    /// holds (see `poll_backend`), so the snapshot always lands
    /// on the untouched mirror, and no event can observe a
    /// half-loaded archive.
    pub(crate) fn poll_archive_load(&mut self) {
        // A staged apply in flight drives its next slice here:
        // the formal pending load the begin installed
        // stays open for the staging's whole lifetime, and this
        // branch runs before the channel checks below so the
        // watchdog and the disconnect path, which belong to the
        // worker phase, can never fire mid-staging. The slices
        // are infallible mirror writes, so a staging has no
        // failure path of its own: the only way it ends early
        // is the session ending, which drops it with the
        // session, exactly as a snapshot landing on a dead
        // session was dropped before.
        if self.session.live.as_ref().is_some_and(|session| session.pending_archive.is_some()) {
            self.advance_archive_apply();
            return;
        }
        let Some(pending) = &self.session.archive_load else {
            return;
        };
        if pending.gen != self.session.archive_load_gen {
            // A load from a superseded start: its snapshot (and
            // the store it carries) belongs to a session that no
            // longer exists. Drop it unapplied.
            self.session.archive_load = None;
            return;
        }
        match pending.rx.try_recv() {
            Ok(load) => {
                self.session.archive_load = None;
                self.begin_archive_apply(load);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                // The watchdog: a load that never lands must
                // not trap the session behind held events and a
                // missing store. Real loads take seconds even on
                // a large archive; two minutes is a wedge, not
                // a slow disk. The worker's late snapshot is
                // dropped with the receiver, store and all.
                if pending.started.elapsed() > ARCHIVE_LOAD_TIMEOUT {
                    self.session.archive_load = None;
                    self.fail_archive_load("the archive load did not finish in time");
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                // The worker died without reporting (a panic in
                // the read): the store went with it, so the
                // session continues without its archive, the
                // designed archive-unavailable state.
                self.session.archive_load = None;
                self.fail_archive_load("the archive load worker stopped");
            }
        }
    }

    /// Settles a deferred archive load that will never land.
    /// The history snapshot is lost, so the failure is recorded
    /// as start state, which the connect screen presents, with
    /// the wording an archive that failed to open uses. The
    /// store, though, is recovered: the one that went to the
    /// load worker never comes back, so a fresh store opens on
    /// the same file from the coordinates `start_live` kept.
    /// The archive runs in WAL mode and the worker only ever
    /// reads, so the fresh connection coexists with a wedged
    /// worker, and on the worker-death path the worker's
    /// connection is already gone. With a store installed,
    /// every archive write from here on lands again instead of
    /// being silently skipped for the rest of the session.
    /// Only when the reopen itself fails does
    /// the session stay in the presented archive-unavailable
    /// state, exactly like an archive that failed to open.
    pub(crate) fn fail_archive_load(&mut self, reason: &str) {
        if self.session.live.as_ref().is_some_and(|session| session.store.is_none()) {
            if let Some((path, key)) = &self.session.archive_reopen {
                if let Ok(store) = store::Store::open(path, key) {
                    if let Some(session) = &mut self.session.live {
                        session.store = Some(store);
                    }
                }
            }
        }
        let message = format!("Chat archive unavailable: {reason}");
        self.session.live_start_error = Some(message.clone());
        self.shell.notice = Some(Notice::error(message));
    }

    /// Begins installing one archive snapshot into the mirror:
    /// stage 0 of the staged apply. The chat list and
    /// the per-chat metadata (JIDs, activity times, DM names)
    /// land here, in the frame the snapshot arrives, so the
    /// list is usable immediately; the store is installed too,
    /// so archive writes work from here on. The messages
    /// themselves are NOT seeded here: they move into
    /// [`PendingArchiveApply`] on the session and are seeded
    /// slice by slice by [`App::advance_archive_apply`] on the
    /// following frames, so a large archive never costs one
    /// frame of O(total messages) on the UI thread.
    ///
    /// The event-ordering invariant survives the staging
    /// because `poll_backend` holds event application while
    /// `self.archive_load` is set, so this begin keeps a formal
    /// pending load open (a fresh channel whose sender the
    /// staging state holds, which therefore never delivers and
    /// never disconnects) until the last slice lands. Queued
    /// backend events still apply only after the snapshot is
    /// fully installed, in their original order, and the
    /// restore gate keeps presenting the load as in flight for
    /// exactly as long as it did before.
    pub(crate) fn begin_archive_apply(&mut self, load: ArchiveLoad) {
        let ArchiveLoad { store, avatars, chats, messages, call_records, problems } = load;
        let Some(mut session) = self.session.live.take() else {
            // The session ended while its load was in flight:
            // the snapshot, and the store it carries, belonged
            // to it and go with it.
            return;
        };
        session.store = Some(store);
        // Stored profile pictures seed the avatar cache:
        // positives stage their bytes for first display,
        // negatives remember when they were answered.
        for (jid, _picture_id, bytes, fetched_at) in avatars {
            match bytes {
                Some(bytes) => {
                    session.put_avatar_bytes(jid, bytes);
                }
                None => {
                    session.avatar_missing.insert(jid, fetched_at);
                }
            }
        }
        for chat in &chats {
            session.jids.insert(jid_id(&chat.jid), chat.jid.clone());
            session.times.insert(jid_id(&chat.jid), chat.timestamp);
            // A direct chat's resolved title is the
            // contact's display name: it seeds the name
            // directory under the chat's JID and, once the
            // session learns the person's other form, under
            // that form too (the saved-contacts handler
            // backfills pairings learned later).
            if chat.kind == backend::LiveChatKind::Dm
                && !chat.title.is_empty()
                && !is_unresolved_identifier(&chat.title)
            {
                session.insert_name_all_forms(&chat.jid, &chat.title);
            }
        }
        // Archives written before the status fix can hold the
        // bogus "status" DM row for status@broadcast: it never
        // becomes a chat here (its stored messages stay in the
        // archive, unrendered, for the Updates round).
        self.chatlist.chats = chats
            .iter()
            .filter(|c| c.jid != "status@broadcast" && c.kind != backend::LiveChatKind::Broadcast)
            .map(to_chat)
            .collect();
        // The formal pending load that keeps event application
        // held while the slices run (see the doc comment
        // above): its sender lives in the staging state, so
        // the channel stays open and silent for exactly the
        // staging's lifetime.
        let (hold_tx, hold_rx) = std::sync::mpsc::channel();
        self.session.archive_load = Some(PendingArchiveLoad {
            rx: hold_rx,
            gen: self.session.archive_load_gen,
            started: std::time::Instant::now(),
        });
        session.pending_archive = Some(PendingArchiveApply {
            _hold: hold_tx,
            chat_jids: chats.iter().map(|chat| chat.jid.clone()).collect(),
            messages,
            call_records,
            problems,
            poll_secrets: Vec::new(),
            next_chat: 0,
            next_message: 0,
            current_rows: Vec::new(),
            current_index: HashMap::new(),
        });
        self.session.live = Some(session);
    }

    /// Seeds one bounded slice of a staged archive apply and,
    /// when the last chat is seeded, finishes the install.
    /// Called from [`App::poll_archive_load`] once per frame
    /// while a staging is in flight: each call seeds at most
    /// [`ARCHIVE_SLICE_MESSAGE_CAP`] messages and stops at the
    /// event drain's frame budget ([`EVENT_FRAME_BUDGET`]), so
    /// the UI paints between slices. A slice always makes
    /// progress (the budget is only consulted after some work
    /// has been done), so the staging terminates structurally,
    /// chat by chat, with no watchdog needed of its own.
    pub(crate) fn advance_archive_apply(&mut self) {
        let Some(mut session) = self.session.live.take() else {
            return;
        };
        let Some(mut staging) = session.pending_archive.take() else {
            self.session.live = Some(session);
            return;
        };
        let started = std::time::Instant::now();
        let mut seeded = 0usize;
        let mut completed = 0usize;
        while staging.next_chat < staging.chat_jids.len() {
            if (seeded > 0 || completed > 0) && started.elapsed() >= EVENT_FRAME_BUDGET {
                break;
            }
            let chat_index = staging.next_chat;
            let chat_id = jid_id(&staging.chat_jids[chat_index]);
            let total = staging.messages[chat_index].len();
            if staging.next_message == 0 && total > MIRROR_RETENTION_BACKGROUND {
                // The background retention tier applies at the
                // seed too: no chat is open while the archive
                // seeds, so every chat seeds only its newest
                // background rows. The skipped rows stay in the
                // archive and page back on demand; their
                // per-message side state is seeded then, by the
                // paging path, exactly as it is here.
                staging.next_message = total - MIRROR_RETENTION_BACKGROUND;
            }
            let take = archive_slice_len(total - staging.next_message, seeded);
            for _ in 0..take {
                let (m, flags) = &staging.messages[chat_index][staging.next_message];
                self.seed_archived_message(&mut session, m, *flags, &mut staging.poll_secrets);
                let converted = to_message_with_flags(m, *flags);
                staging.current_index.insert(converted.id, staging.current_rows.len());
                staging.current_rows.push((m.timestamp, converted));
                staging.next_message += 1;
                seeded += 1;
                if started.elapsed() >= EVENT_FRAME_BUDGET {
                    break;
                }
            }
            if staging.next_message < total {
                break;
            }
            // The chat is fully seeded: its rows and position
            // index land together, so no reader can observe a
            // chat whose index disagrees with its vec. The
            // loaded vec is final for now, so its index starts
            // complete and the first sync's lookups are O(1)
            // from the first message.
            let rows = std::mem::take(&mut staging.current_rows);
            let index = std::mem::take(&mut staging.current_index);
            // The seeded rows join the ephemeral index as they
            // land: an archived disappearing message
            // must expire on schedule after a restart, not
            // wait for the reconciliation scan to find it.
            for (_, m) in &rows {
                session.seed_ephemeral(chat_id, m.id, m.expires_at);
            }
            if let Some(existing) = session.messages.remove(&chat_id) {
                // Rows filed while the staging ran (a local
                // echo sent into a chat whose history had not
                // landed yet) stay after the archived rows, and
                // the index is rebuilt over the merged vec.
                let mut merged = rows;
                merged.extend(existing);
                session.messages.insert(chat_id, merged);
                session.rebuild_msg_index(chat_id);
                // The merge can exceed the retention window
                // when many rows were filed during the staging:
                // the same trim as every other install path.
                session.trim_chat_window(chat_id, None);
            } else {
                session.messages.insert(chat_id, rows);
                session.msg_index.insert(chat_id, index);
                session.msg_index_complete.insert(chat_id);
            }
            staging.next_chat += 1;
            staging.next_message = 0;
            completed += 1;
        }
        if staging.next_chat >= staging.chat_jids.len() {
            self.finish_archive_apply(session, staging);
        } else {
            session.pending_archive = Some(staging);
            self.session.live = Some(session);
        }
    }

    /// Finishes a staged archive apply whose last chat has
    /// been seeded: the post-seeding steps run here, in
    /// order. The formal
    /// pending load closes last of all, so the events that
    /// queued behind the staging apply only from the next
    /// application block on, in their original order.
    pub(crate) fn finish_archive_apply(
        &mut self,
        session: LiveSession,
        staging: PendingArchiveApply,
    ) {
        let PendingArchiveApply { call_records, problems, poll_secrets, .. } = staging;
        self.session.live = Some(session);
        // The archive's favorite flags belong to the chats just
        // loaded: the conversion cannot carry them (they are
        // not part of the synced chat row), so they are applied
        // from the archive's own record here.
        self.apply_stored_favorites();
        // The snapshot is installed; before anything reads the
        // archive, rows whose disappearing timer ran out while
        // the app was away are deleted from the archive itself.
        // The mirror-bound expiry mechanisms can
        // never reach a row outside the seed window, so without
        // this pass every restart would re-strand the same
        // already-expired rows and the archive-fed panels and
        // search would keep serving their bodies. The pass runs
        // under the wall clock the load finished with; rows it
        // removes move the archive starred generation like any
        // other archive deletion.
        if let Some(session) = &mut self.session.live {
            if let Some(store) = &session.store {
                if let Ok(removed) = store.delete_expired_messages(crate::state::now_unix()) {
                    if !removed.is_empty() {
                        session.note_archive_starred_change();
                        // The rows are gone; each row's saved
                        // download and cached playback file
                        // goes with it.
                        let data_dir = backend::data_dir();
                        for (chat_jid, id) in &removed {
                            backend::remove_download_for_message(&data_dir, chat_jid, id);
                        }
                    }
                }
            }
        }
        if !problems.is_empty() {
            // A partial load: the archive opened and the rest
            // loaded, but something was lost on the way in and
            // the user hears about it exactly once.
            self.shell.notice = Some(Notice::error(format!(
                "Some saved data could not be read: {}. Everything else loaded normally.",
                problems.join("; ")
            )));
        }
        // The Calls panel's live history came with the
        // snapshot, read from the same archive at the same
        // point the chats were. Entries recorded while the
        // load was in flight (their archive rows could not be
        // written yet) are kept after the archived ones, and
        // the recorded set unions both, so no call is ever
        // entered twice.
        for record in &call_records {
            self.calls.recorded_ids.insert(record.call_id.clone());
        }
        let archived_entry_ids: std::collections::HashSet<u64> =
            call_records.iter().map(|record| record.id).collect();
        let mut entries: Vec<core::model::CallEntry> =
            call_records.iter().map(to_call_entry).collect();
        entries.extend(
            self.calls
                .live_entries
                .iter()
                .filter(|entry| !archived_entry_ids.contains(&entry.id))
                .cloned(),
        );
        self.calls.live_entries = entries;
        // Entering live mode is a chat switch too (the Add
        // account path starts it from a running demo session):
        // the composer state of the chat being left parks under
        // its own id, and the first live chat starts from a
        // clean composer, never with demo state inside it.
        let first_live = self.chatlist.chats.first().map_or(0, |c| c.id);
        let previous = self.chatlist.selected_chat;
        self.switch_composer_chat(previous, first_live);
        self.chatlist.selected_chat = first_live;
        self.sync_conversation();
        // The deferred --community hook resolves now that the
        // chat list it derives from exists.
        if let Some(id) = self.chatlist.pending_community.take() {
            if self.communities().iter().any(|c| c.id == id) {
                self.panels.open_community = Some(id);
            }
        }
        for cmd in poll_secrets {
            self.send_backend(cmd);
        }
        // The seeded chats' mention badges derive from their
        // unread tails now that the tails are in the mirror:
        // the rows were installed with the conversion's zero
        // (see begin_archive_apply), and the seeding that
        // files the tails finishes here. When the account's
        // addresses are not known yet the derivation skips,
        // and the own-profile landing re-derives instead.
        self.refresh_mention_badges();
        // The snapshot is fully installed: the formal pending
        // load closes here, which is what releases the held
        // backend events.
        self.session.archive_load = None;
    }

    /// Seeds one archived message's per-message state into the
    /// session and app mirrors: the per-message fill of the
    /// seeding loop. The
    /// message's row itself is converted and filed by the
    /// caller ([`App::advance_archive_apply`]); this fills
    /// everything around the row. Poll and event creation
    /// secrets are not sent from here: they collect into
    /// `poll_secrets` and are handed back to the backend when
    /// the apply finishes, once the session exists to send
    /// commands through.
    pub(crate) fn seed_archived_message(
        &mut self,
        session: &mut LiveSession,
        m: &backend::LiveMessage,
        flags: i64,
        poll_secrets: &mut Vec<BackendCommand>,
    ) {
        if flags != 0 {
            session.flags.insert(message_id(&m.chat_jid, &m.id), flags);
        }
        // An opened view-once message stays
        // opened across restarts: seed the
        // session's opened set from the stored
        // flag.
        if flags & store::FLAG_VIEW_ONCE_OPENED != 0 {
            self.media.opened_view_once.insert(message_id(&m.chat_jid, &m.id));
        }
        // Archived messages must stay actionable
        // after a restart: per-message live actions
        // look the protocol id up here, so this map is
        // filled for archived messages too, or every
        // action on history would silently no-op.
        self.session.protocol_ids.insert(message_id(&m.chat_jid, &m.id), m.id.clone());
        // The author's JID is seeded the same
        // way: a group reaction must name the
        // author, and an archived message whose
        // author was never seeded could not be
        // reacted to after a restart.
        if let Some(jid) = &m.sender_jid {
            self.note_sender_jid(message_id(&m.chat_jid, &m.id), jid);
        }
        // A photo's re-download reference is
        // seeded the same way, so a photo from
        // before this session can still be
        // fetched for display.
        if let Some(reference) = &m.photo_ref {
            session.photo_refs.insert(message_id(&m.chat_jid, &m.id), reference.clone());
        }
        // A voice note's reference is seeded
        // the same way, for playback.
        if let Some(reference) = &m.voice_ref {
            session.voice_refs.insert(message_id(&m.chat_jid, &m.id), reference.clone());
        }
        // A video's reference and thumbnail
        // are seeded the same way, for
        // playback and presentation.
        if let Some(reference) = &m.video_ref {
            session.video_refs.insert(message_id(&m.chat_jid, &m.id), reference.clone());
        }
        if let Some(thumb) = &m.video_thumbnail {
            session.put_video_thumb(message_id(&m.chat_jid, &m.id), thumb.clone());
        }
        if let Some(reference) = &m.poster_ref {
            session.poster_refs.insert(message_id(&m.chat_jid, &m.id), reference.clone());
        }
        if let (Some(w), Some(h)) = (m.video_width, m.video_height) {
            session.video_dims.insert(message_id(&m.chat_jid, &m.id), (w, h));
        }
        // A sticker's reference and a
        // photo's thumbnail are seeded the
        // same way.
        if let Some(reference) = &m.sticker_ref {
            session.sticker_refs.insert(message_id(&m.chat_jid, &m.id), reference.clone());
        }
        if let Some(thumb) = &m.photo_thumbnail {
            session.put_photo_thumb(message_id(&m.chat_jid, &m.id), thumb.clone());
        }
        // The media extras seed the same
        // way: document references and
        // thumbnails, the GIF flag, sticker
        // animation state, location
        // snapshots, preview images and the
        // view-once set.
        if let Some(reference) = &m.document_ref {
            session.document_refs.insert(message_id(&m.chat_jid, &m.id), reference.clone());
        }
        if let Some(thumb) = &m.document_thumbnail {
            session.document_thumbs.insert(message_id(&m.chat_jid, &m.id), thumb.clone());
        }
        if m.gif_playback {
            session.gif_videos.insert(message_id(&m.chat_jid, &m.id));
        }
        if m.sticker_animated || m.sticker_lottie {
            session
                .sticker_anim
                .insert(message_id(&m.chat_jid, &m.id), (m.sticker_animated, m.sticker_lottie));
        }
        if let Some(thumb) = &m.sticker_thumbnail {
            session.sticker_thumbs.insert(message_id(&m.chat_jid, &m.id), thumb.clone());
        }
        if let Some(thumb) = &m.location_thumbnail {
            session.location_thumbs.insert(message_id(&m.chat_jid, &m.id), thumb.clone());
        }
        if let Some(thumb) = m.link_preview.as_ref().and_then(|p| p.thumbnail.as_ref()) {
            session.preview_thumbs.insert(message_id(&m.chat_jid, &m.id), thumb.clone());
        }
        if m.view_once {
            session.view_once_ids.insert(message_id(&m.chat_jid, &m.id));
        }
        if !m.mentions.is_empty() {
            session.message_mentions.insert(message_id(&m.chat_jid, &m.id), m.mentions.clone());
        }
        // A stored sender label seeds the
        // name directory under its JID and the
        // sender's known counterpart form, so
        // mentions in archived messages
        // resolve on the first frame too.
        if let (Some(jid), Some(name)) = (&m.sender_jid, &m.sender) {
            if !name.is_empty() && !is_unresolved_identifier(name) {
                session.insert_name_all_forms(jid, name);
            }
        }
        // A poll's per-voter ballots are seeded
        // the same way, so the next vote event
        // replaces the right previous ballot
        // instead of double-counting.
        if !m.poll_ballots.is_empty() {
            session.poll_ballots.insert(message_id(&m.chat_jid, &m.id), m.poll_ballots.clone());
        }
        // A poll whose creation secret was
        // archived is re-registered with the
        // backend below, once the session
        // exists to send commands through.
        if let Some(cmd) = poll_secret_registration(m) {
            poll_secrets.push(cmd);
        }
        // Events ride the same two rails:
        // ballots seeded so the next response
        // replaces the right previous answer,
        // and the creation secret re-registered
        // so responses to an event created
        // before this start still decrypt.
        if !m.event_ballots.is_empty() {
            session.event_ballots.insert(message_id(&m.chat_jid, &m.id), m.event_ballots.clone());
        }
        if let Some(cmd) = event_secret_registration(m) {
            poll_secrets.push(cmd);
        }
    }
}

/// A fresh live session's starting state: every map and
/// latch empty, the link status at Starting, the backend
/// channels and the fake flag the only inputs. Split out
/// of `start_live` so that function stays within its
/// fence; the state itself is unchanged.
fn fresh_live_session(channels: backend::BackendChannels, fake: bool) -> LiveSession {
    LiveSession {
        saved_contacts: std::collections::HashMap::new(),
        saved_contact_forms: std::collections::HashMap::new(),
        retired_contact_forms: std::collections::HashMap::new(),
        saved_contacts_report_step: 0,
        orphaned_contact_forms: std::collections::HashSet::new(),
        sync_finishing: false,
        chat_positions: std::collections::HashMap::new(),
        roster_generation: 0,
        archive_starred_generation: 0,
        channels,
        status: LinkStatus::Starting,
        qr: None,
        qr_expires_at: None,
        pair_code: None,
        pair_code_at: None,
        passkey: None,
        passkey_ceremony: Default::default(),
        account: String::new(),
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
        // The store starts unset: when it opened, it is
        // away with the archive-load worker and is installed
        // here when the snapshot lands (see poll_archive_load).
        // An archive that failed to open leaves it unset for
        // the session, exactly as before.
        store: None,
        pending_archive: None,
        jids: HashMap::new(),
        messages: HashMap::new(),
        times: HashMap::new(),
        fake,
        logout_requested: false,
        app_state_resyncing: false,
        flags: HashMap::new(),
        engaged_chats: std::collections::HashSet::new(),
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
        history_boundary: std::collections::HashSet::new(),
        poll_ballots: HashMap::new(),
        event_ballots: HashMap::new(),
    }
}
