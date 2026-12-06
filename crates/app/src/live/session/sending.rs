//! The outbound message path: quoting, pushing local echoes, sending text, applying sent confirmations and resending failures. Split out of `session.rs` under the module fences successor-swap pattern (see MODULES.md).

use super::*;

impl crate::state::App {
    /// Resolves the composer's reply target into the quote that
    /// rides on the wire for the OPEN chat. The protocol id map
    /// is global across chats, so the target must first prove it
    /// belongs to the open conversation: a quote set in another
    /// chat resolves to nothing here instead of landing in the
    /// wrong conversation. (The per-chat parking keeps the
    /// target from ever being foreign in the first place; this
    /// is the boundary check behind it.)
    pub(crate) fn live_quote_for_reply(&self) -> Option<QuotedRef> {
        let (id, _, excerpt) = self.conversation.composer.reply_to.as_ref()?;
        if !self.in_open_conversation(*id) {
            return None;
        }
        let message_id = self.session.protocol_ids.get(id)?.clone();
        let sender_jid = self.session.sender_jids.get(id).cloned();
        Some(QuotedRef {
            message_id,
            sender_jid,
            // The excerpt is resolved at send time, not read
            // from the snapshot parked when the reply was
            // armed: a target edited since then quotes its
            // edited text, and a target deleted for everyone
            // since then quotes its tombstone placeholder,
            // never the wiped body (see `quote_excerpt_now`).
            excerpt: self.quote_excerpt_now(*id, excerpt),
            remote_jid: None,
        })
    }

    /// Appends a locally filed row (a send echo or a
    /// system notice) to the mirror. While a batch flush
    /// is pending, the retention trim the push may run
    /// gets the batch's flag snapshot, so a drained row's
    /// flag word survives for its queued archive write
    /// and for the expiry purge's keep check.
    pub(crate) fn push_local_message(&mut self, chat_id: u64, ts: i64, msg: Message) {
        let mut snapshot = if self.session.event_batch.active {
            Some(std::mem::take(&mut self.session.event_batch.trimmed_flags))
        } else {
            None
        };
        if let Some(session) = &mut self.session.live {
            session.push_message(chat_id, ts, msg, snapshot.as_mut());
        }
        if let Some(map) = snapshot {
            self.session.event_batch.trimmed_flags = map;
        }
        // The trim the push may run drains from the front of the vec, which during
        // a deferred flush is arrival order, not stamp order: the drained rows can
        // include the preview memo's source. Retarget it to the surviving selection.
        if let Some((_, source_id, _)) = self.chatlist.preview_sources.get(&chat_id).cloned() {
            let rows = self.session.live.as_ref().and_then(|s| s.messages.get(&chat_id));
            if rows.is_some_and(|rows| rows.iter().all(|(_, m)| m.id != source_id)) {
                let rows = rows.cloned();
                Self::retarget_preview_source(
                    &mut self.chatlist.preview_sources,
                    &self.session.sender_jids,
                    chat_id,
                    source_id,
                    rows.as_ref(),
                );
            }
        }
    }

    /// Sends a text message to the currently selected live chat,
    /// carrying the reply context when `quoted` is present so the
    /// quote reaches the wire (extendedText contextInfo), and the
    /// mention set the composer picked (empty for most sends), so
    /// the participants ride the wire as `mentionedJid` and the
    /// local echo highlights them like any received mention.
    pub(crate) fn send_live_text(
        &mut self,
        body: &str,
        quoted: Option<QuotedRef>,
        mentions: &[String],
    ) {
        let Some(jid) = self
            .session
            .live
            .as_ref()
            .and_then(|s| s.jids.get(&self.chatlist.selected_chat).cloned())
        else {
            return;
        };
        // The chat's disappearing timer rides on the command so
        // the wire message carries the expiration, and on the
        // local echo so the expiry pass treats it like the
        // backend's upsert will.
        let ephemeral_secs = self
            .chatlist
            .chats
            .iter()
            .find(|c| c.id == self.chatlist.selected_chat)
            .map_or(0, |c| c.ephemeral_secs);
        // The protocol ID is minted HERE, at compose time, in
        // the library's own format: the echo is filed under it,
        // the command carries it to the backend, and the wire
        // stanza goes out under it, so the echo, the send and
        // every later receipt name one ID from birth. A retry of
        // a failed send reuses the same ID (see
        // `resend_failed_message`), which is what makes a retry
        // after a post-write timeout safe: the recipient dedupes
        // on the ID instead of showing the message twice.
        let proto_id = backend::mint_message_id();
        let dispatched = self.send_backend_outcome(BackendCommand::SendText {
            chat_jid: jid.clone(),
            send_id: Some(proto_id.clone()),
            body: body.to_owned(),
            mentions: mentions.to_vec(),
            quoted,
            ephemeral_secs,
        });
        // Local echo, marked Sending; the backend's own upsert (when
        // it comes back) replaces it, see `apply_message_upsert`.
        self.conversation.sent_counter += 1;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
        let echo_app_id = message_id(&jid, &proto_id);
        let echo = Message {
            // A command that never reached the worker settles
            // as Failed at once: nothing will ever confirm it,
            // and Failed is the state resend acts on.
            delivery: Some(if dispatched { Delivery::Sending } else { Delivery::Failed }),
            expires_at: if ephemeral_secs > 0 {
                u64::try_from(now + i64::from(ephemeral_secs)).unwrap_or(0)
            } else {
                0
            },
            ..Message::mine(echo_app_id, body.to_owned(), "…")
        };
        self.session.protocol_ids.insert(echo_app_id, proto_id.clone());
        // push_local_message records the append in the position
        // index and the ephemeral index, the same discipline
        // every other push follows.
        self.push_local_message(self.chatlist.selected_chat, now, echo);
        if !mentions.is_empty() {
            // The echo's mention set joins the same side table
            // received messages file into, so the sender's own
            // bubble highlights its mentions from the first frame
            // (the backend's upsert will re-file the same set).
            if let Some(session) = &mut self.session.live {
                session.message_mentions.insert(echo_app_id, mentions.to_vec());
            }
        }
        if let Some(session) = &mut self.session.live {
            // The pending echo is persisted BEFORE the send can
            // resolve: if the app dies mid-send, the archive
            // restores the row as Sending (never as sent), and a
            // later upsert or receipt for the same protocol ID
            // reconciles it. Without this write the echo existed
            // only in memory and vanished on restart.
            if let Some(store) = &session.store {
                let mut archived = backend::LiveMessage::text(
                    proto_id.clone(),
                    jid.clone(),
                    None,
                    body.to_owned(),
                    now,
                    true,
                );
                archived.delivery = Some(if dispatched {
                    backend::DeliveryState::Sending
                } else {
                    backend::DeliveryState::Failed
                });
                archived.mentions = mentions.to_vec();
                if ephemeral_secs > 0 {
                    archived.expires_at = now + i64::from(ephemeral_secs);
                }
                let _ = store.upsert_message(&archived, 0);
            }
        }
        self.sync_conversation();
    }

    /// Binds a pending local echo of a chat to the protocol ID
    /// the backend's send went out under, and marks it Sent: the
    /// server accepted the message, which is what the single
    /// tick means. The bind is by ID first: every live send
    /// files its echo under the protocol ID minted at compose
    /// time, so it matches directly (and a Failed echo
    /// re-confirmed by a successful resend binds the same way).
    /// The oldest-pending bind remains only as a safety net
    /// for an uncorrelated confirmation whose ID the echo
    /// does not carry. A correlated confirmation (`echo_id`,
    /// carried by sends whose protocol ID the library assigned,
    /// such as comments) binds to that echo alone: when no echo
    /// answers to the correlated ID, nothing binds, because the
    /// oldest pending echo of the chat belongs to a different
    /// send and settling it would confirm a message the server
    /// may never have accepted. From here the backend's own
    /// upsert replaces the echo by ID and receipts find it
    /// directly.
    pub(crate) fn apply_message_sent(
        &mut self,
        chat_jid: &str,
        proto_id: &str,
        echo_id: Option<&str>,
    ) {
        let chat_id = jid_id(chat_jid);
        let mid = message_id(chat_jid, proto_id);
        self.session.protocol_ids.insert(mid, proto_id.to_owned());
        let echo_mid = echo_id.map(|id| message_id(chat_jid, id));
        let mut bound = false;
        let mut bound_old_proto: Option<String> = None;
        if let Some(session) = &mut self.session.live {
            // The search enumerates positions so the index entry
            // can follow the bind when the echo still carries a
            // synthetic ID: the echo's row keeps its slot, only
            // its ID changes.
            let bind = session.messages.get_mut(&chat_id).and_then(|entry| {
                let exact = entry.iter().position(|row| {
                    row.1.id == mid
                        && row.1.is_mine()
                        && matches!(row.1.delivery, Some(Delivery::Sending | Delivery::Failed))
                });
                let pos = exact.or_else(|| {
                    if let Some(echo_mid) = &echo_mid {
                        // A correlated confirmation settles only
                        // its own echo (filed under the correlated
                        // ID), never another send's pending echo.
                        return entry.iter().position(|row| {
                            &row.1.id == echo_mid
                                && row.1.is_mine()
                                && matches!(
                                    row.1.delivery,
                                    Some(Delivery::Sending | Delivery::Failed)
                                )
                        });
                    }
                    entry
                        .iter()
                        .enumerate()
                        .filter(|item| {
                            item.1 .1.delivery == Some(Delivery::Sending) && item.1 .1.is_mine()
                        })
                        .min_by_key(|item| item.1 .0)
                        .map(|(pos, _)| pos)
                })?;
                let stamp = entry[pos].0;
                let echo = &mut entry[pos].1;
                let old_id = echo.id;
                echo.id = mid;
                echo.delivery = Some(Delivery::Sent);
                // The confirmation is what dates the echo:
                // it went out at the row's stamp, so the
                // bubble can show its clock time from here
                // on instead of waiting for a receipt (or
                // forever, when none names it).
                if echo.time == "\u{2026}" {
                    echo.time = crate::live::fmt_time(stamp);
                }
                Some((pos, old_id))
            });
            if let Some((pos, old_id)) = bind {
                bound_old_proto = self.session.protocol_ids.get(&old_id).cloned();
                if old_id != mid {
                    session.reindex_message_id(chat_id, pos, old_id, mid);
                    // The preview memo follows the rename, or it names a dead ID.
                    if let Some((ts, id, jid)) =
                        self.chatlist.preview_sources.get(&chat_id).cloned()
                    {
                        if id == old_id {
                            self.chatlist.preview_sources.insert(chat_id, (ts, mid, jid));
                        }
                    }
                }
                bound = true;
            }
        }
        if bound {
            // The confirmed echo is the chat's newest row:
            // the chat row's preview, time, and ticks
            // follow it, the same refresh an upsert of the
            // message would have run. Without this the row
            // stayed on the previous message until some
            // unrelated upsert happened to move it.
            self.refresh_preview_from_mirror(chat_id);
        }
        if bound {
            // A send whose wire ID the library assigned (a
            // channel comment) filed its pending archive row
            // under the app-minted ID: migrate that row to the
            // confirmed protocol ID, or the minted row stays
            // Sending forever and resend refuses it as unsettled.
            // Outside a batch the delivery advance lands on the
            // minted row BEFORE the rekey, so the Sent state
            // travels with the row to its new ID: a rekey that
            // fails (or a stop between the two writes) then
            // leaves a Sent row under the minted ID instead of
            // a Sending row no later write can advance, and a
            // rekey that finds no minted row (the confirmed
            // upsert landed first) falls through to the write
            // under the confirmed ID below.
            let store = self.session.live.as_ref().and_then(|session| session.store.as_ref());
            let migrated = match bound_old_proto.as_deref() {
                Some(old_proto) if old_proto != proto_id => {
                    // A confirmed row already under the new ID
                    // means the rekey drops the minted row
                    // instead of renaming it: the advance then
                    // dies with the minted row, so the write
                    // under the confirmed ID below must still
                    // run. Only a true rename carries the
                    // advance to the new ID.
                    let rename = store.is_some_and(|store| {
                        !store.has_message(chat_jid, proto_id).unwrap_or(true)
                    });
                    let mut advanced = false;
                    if !self.session.event_batch.active {
                        if let Some(store) = store {
                            advanced = store
                                .set_message_delivery(
                                    chat_jid,
                                    old_proto,
                                    backend::DeliveryState::Sent,
                                )
                                .unwrap_or(false);
                        }
                    }
                    let rekeyed = store.is_some_and(|store| {
                        store.rekey_message(chat_jid, old_proto, proto_id).unwrap_or(false)
                    });
                    Some(advanced && rekeyed && rename)
                }
                _ => None,
            };
            // The confirmation is archived through the monotonic
            // delivery path: a pending row advances to Sent, and
            // a row the receipts already advanced further is
            // never lowered. Inside a batch the write queues
            // with the batch's other delivery writes. A row the
            // advance-and-rekey above already settled is not
            // written twice.
            if self.session.event_batch.active {
                self.session.event_batch.delivery_writes.push((
                    chat_jid.to_owned(),
                    proto_id.to_owned(),
                    backend::DeliveryState::Sent,
                ));
            } else if migrated != Some(true) {
                if let Some(store) = store {
                    let _ = store.set_message_delivery(
                        chat_jid,
                        proto_id,
                        backend::DeliveryState::Sent,
                    );
                }
            }
            if self.chatlist.selected_chat == chat_id {
                self.sync_conversation();
            }
        }
    }

    /// Marks every pending send echo as failed after a backend
    /// crash. Without this, a failed send sat in "Sending"
    /// forever and silently vanished on restart. A crash
    /// takes every in-flight send with it, across
    /// all chats; a single send's failure is not this path's to
    /// mark, it arrives typed as
    /// [`BackendEvent::MessageSendFailed`] and binds per chat
    /// through [`Self::fail_chat_sending_echo`].
    pub(crate) fn fail_pending_echoes(&mut self) {
        let mut touched = false;
        let mut flipped: Vec<(String, String)> = Vec::new();
        if let Some(session) = &mut self.session.live {
            for (chat_id, msgs) in session.messages.iter_mut() {
                for (_, m) in msgs.iter_mut() {
                    if m.delivery == Some(Delivery::Sending) {
                        m.delivery = Some(Delivery::Failed);
                        touched = true;
                        if let (Some(jid), Some(proto)) =
                            (session.jids.get(chat_id), self.session.protocol_ids.get(&m.id))
                        {
                            flipped.push((jid.clone(), proto.clone()));
                        }
                    }
                }
            }
            // The flip is archived like the per-send failure
            // (fail_chat_sending_echo): without it a restart
            // reloads the compose-time rows as Sending and
            // the resend path, which requires Failed, refuses
            // them.
            if let Some(store) = &session.store {
                for (jid, proto) in &flipped {
                    let _ = store.set_local_delivery(jid, proto, backend::DeliveryState::Failed);
                }
            }
        }
        if touched {
            self.sync_conversation();
        }
    }

    /// Marks the echo a send failure names as failed and
    /// returns a copy of it, the binding for
    /// [`BackendEvent::MessageSendFailed`]. The event names its
    /// chat AND the protocol ID the send carried, so the bind
    /// is exact: the echo filed under that ID (a compose-time
    /// text echo, or a synthetic echo this failure is the first
    /// news of, which takes the protocol ID here so later
    /// evidence finds it) is the one that failed. The
    /// oldest-pending bind remains only as the fallback for an
    /// ID no echo can claim. The failed echo keeps its protocol
    /// ID bound in `protocol_ids`: Failed means unconfirmed, so
    /// a later upsert or receipt carrying that ID reconciles
    /// the echo instead of filing a duplicate (see
    /// `apply_message_upsert` and the receipt handler).
    pub(crate) fn fail_chat_sending_echo(
        &mut self,
        chat_jid: &str,
        proto_id: &str,
    ) -> Option<Message> {
        let chat_id = jid_id(chat_jid);
        let mid = message_id(chat_jid, proto_id);
        // The echo this failure names, when an earlier bind
        // (or a resend) recorded it under a synthetic ID.
        let recorded = self
            .session
            .protocol_ids
            .iter()
            .find(|(_, proto)| proto.as_str() == proto_id)
            .map(|(app_id, _)| *app_id);
        let mut failed = None;
        let mut rebind: Option<(usize, u64)> = None;
        if let Some(session) = &mut self.session.live {
            if let Some(entry) = session.messages.get_mut(&chat_id) {
                let exact = entry.iter().position(|row| {
                    row.1.id == mid
                        && row.1.is_mine()
                        && matches!(row.1.delivery, Some(Delivery::Sending | Delivery::Failed))
                });
                let by_record = recorded.and_then(|app_id| {
                    entry.iter().position(|row| {
                        row.1.id == app_id
                            && row.1.is_mine()
                            && row.1.delivery == Some(Delivery::Sending)
                    })
                });
                // Oldest by stored timestamp, the ordering the
                // legacy success bind used.
                let oldest = entry
                    .iter()
                    .enumerate()
                    .filter(|item| {
                        item.1 .1.delivery == Some(Delivery::Sending) && item.1 .1.is_mine()
                    })
                    .min_by_key(|item| item.1 .0)
                    .map(|(pos, _)| pos);
                if let Some(pos) = exact.or(by_record).or(oldest) {
                    let echo = &mut entry[pos].1;
                    let old_id = echo.id;
                    echo.id = mid;
                    echo.delivery = Some(Delivery::Failed);
                    failed = Some(echo.clone());
                    if old_id != mid {
                        rebind = Some((pos, old_id));
                    }
                }
            }
            if let Some((pos, old_id)) = rebind {
                session.reindex_message_id(chat_id, pos, old_id, mid);
                if let Some((ts, id, jid)) = self.chatlist.preview_sources.get(&chat_id).cloned() {
                    if id == old_id {
                        self.chatlist.preview_sources.insert(chat_id, (ts, mid, jid));
                    }
                }
            }
            // The failure is a local outbox transition, archived
            // exactly (Sending and Failed share a rank, so the
            // monotonic receipt path could never record it).
            if failed.is_some() {
                if let Some(store) = &session.store {
                    let _ = store.set_local_delivery(
                        chat_jid,
                        proto_id,
                        backend::DeliveryState::Failed,
                    );
                }
            }
        }
        if failed.is_some() {
            self.session.protocol_ids.insert(mid, proto_id.to_owned());
            if self.chatlist.selected_chat == chat_id {
                self.sync_conversation();
            }
        }
        failed
    }

    /// Restores a failed text send's body into its chat's
    /// composer draft, through the same per-chat draft parking
    /// the composer itself uses (the live draft for the open
    /// chat, the parked map for any other), and persists it the
    /// way a typed draft is persisted. Only an empty draft is
    /// filled: text the user has typed since the send is theirs
    /// and is never clobbered by a late failure.
    pub(crate) fn restore_failed_text_draft(&mut self, chat_id: u64, body: &str) {
        if body.is_empty() {
            return;
        }
        if self.chatlist.selected_chat == chat_id {
            if self.conversation.composer.draft.trim().is_empty() {
                self.conversation.composer.draft = body.to_owned();
                let _ = self.persist_settings();
            }
        } else if self
            .conversation
            .composer
            .chat_drafts
            .get(&chat_id)
            .is_none_or(|draft| draft.trim().is_empty())
        {
            self.conversation.composer.chat_drafts.insert(chat_id, body.to_owned());
            let _ = self.persist_settings();
        }
    }

    /// Warms the backend's send caches for one chat (the
    /// fire-and-forget [`BackendCommand::WarmChatCache`]): a
    /// later send to the chat then skips the preparatory
    /// queries it would otherwise pay inline. Called when a
    /// conversation is opened and for the open chat when a
    /// sync episode begins. No session (demo mode) is a no-op,
    /// and there is no answer event to wait for.
    pub(crate) fn warm_chat_cache(&mut self, chat_id: u64) {
        if let Some(jid) = self.live_jid(chat_id) {
            self.send_backend(BackendCommand::WarmChatCache { chat_jid: jid });
        }
    }

    /// Re-dispatches the send behind one failed echo of the
    /// open chat and flips the echo back to Sending, so the
    /// usual MessageSent bind confirms the retry on the same
    /// bubble. Returns false (and sends nothing) when the
    /// message is not a failed own echo, or its kind carries no
    /// reusable payload: media echoes keep no bytes (the file
    /// would have to be picked again), so they cannot be
    /// re-dispatched honestly from the echo. Interactive
    /// answers are the exception: their wire spec is retained
    /// at answer time (`SessionState::interactive_answers`),
    /// so a failed answer's retry re-dispatches the answer
    /// itself, never its label as a plain text.
    ///
    /// The retry goes out under the echo's OWN protocol ID (the
    /// ID bound when the original send was filed or when its
    /// failure landed), not a fresh one: a failure that landed
    /// after the write (see [`Delivery::Failed`]) is then a
    /// duplicate the recipient dedupes on the ID, not a second
    /// copy of the message. An echo whose ID was never bound
    /// (no failure event ever named it) has nothing to reuse
    /// and is refused rather than resent under a guessed ID.
    pub(crate) fn resend_failed_message(&mut self, msg_id: u64) -> bool {
        let chat_id = self.chatlist.selected_chat;
        let Some(jid) = self.live_jid(chat_id) else {
            return false;
        };
        let Some(msg) = self
            .session
            .live
            .as_ref()
            .and_then(|s| s.messages.get(&chat_id))
            .and_then(|entry| entry.iter().find(|(_, m)| m.id == msg_id))
            .map(|(_, m)| m.clone())
        else {
            return false;
        };
        if msg.delivery != Some(Delivery::Failed) || !msg.is_mine() {
            return false;
        }
        let Some(proto_id) = self.session.protocol_ids.get(&msg_id).cloned() else {
            return false;
        };
        let ephemeral_secs = self.ephemeral_secs_of(chat_id);
        // A comment echo is a Text-kind message whose wire
        // form is the comment send, not a plain text: without
        // its parent linkage a resend would land as an
        // unthreaded chat message. Resolve the parent's
        // protocol identity the same way the original send
        // did; a parent this session cannot name refuses the
        // resend instead of degrading it.
        //
        // Known limitation (CodeRabbit #127, architecture
        // finding): the same-ID duplicate protection the doc
        // above describes for the other kinds does not carry
        // to comments. The library's comments facade mints a
        // fresh wire ID per send and accepts no caller-chosen
        // ID, so a comment retry whose original attempt reached
        // WhatsApp but whose outcome was lost can publish a
        // second comment under the same post. Closing this
        // needs an idempotency key in the library facade; the
        // resend itself stays, because a comment that never
        // left the app (the common failure: rejected, offline)
        // must remain retryable as a comment.
        let comment_resend = match msg.comment_parent {
            Some(parent_app) => {
                let Some(parent_proto) = self.session.protocol_ids.get(&parent_app).cloned() else {
                    return false;
                };
                let parent_sender = self.session.sender_jids.get(&parent_app).cloned();
                let parent_from_me = self
                    .session
                    .live
                    .as_ref()
                    .and_then(|s| s.messages.get(&chat_id))
                    .and_then(|entry| entry.iter().find(|(_, m)| m.id == parent_app))
                    .is_some_and(|(_, m)| m.is_mine());
                Some((parent_proto, parent_sender, parent_from_me))
            }
            None => None,
        };
        // An interactive answer's echo is a plain text
        // message; without the retained spec it would fall
        // into the Text arm below and resend as a plain text,
        // losing the answer's binding to the original.
        let command = if let Some((parent_proto, parent_sender, parent_from_me)) = comment_resend {
            BackendCommand::SendComment {
                chat_jid: jid.clone(),
                send_id: Some(proto_id.clone()),
                parent_id: parent_proto,
                parent_sender_jid: parent_sender,
                parent_from_me,
                body: msg.body.clone(),
            }
        } else if let Some(answer) = self.session.interactive_answers.get(&msg_id) {
            BackendCommand::SendInteractiveResponse {
                chat_jid: jid.clone(),
                send_id: Some(proto_id.clone()),
                message_id: answer.message_id.clone(),
                sender_jid: answer.sender_jid.clone(),
                from_me: false,
                is_list: answer.is_list,
                flavor: answer.flavor,
                choice_index: answer.choice_index,
                choice_id: answer.choice_id.clone(),
                choice_text: answer.choice_text.clone(),
            }
        } else {
            match &msg.kind {
                MessageKind::Text => BackendCommand::SendText {
                    chat_jid: jid.clone(),
                    send_id: Some(proto_id.clone()),
                    body: msg.body.clone(),
                    // The echo's mention set is retained in the
                    // session's side table (filed at send time and
                    // by upserts), so a retry carries the same
                    // mentions as the original send.
                    mentions: self
                        .session
                        .live
                        .as_ref()
                        .and_then(|s| s.message_mentions.get(&msg_id).cloned())
                        .unwrap_or_default(),
                    // The quote context is not retained on the echo
                    // in wire form, so a resent text goes out plain.
                    quoted: None,
                    ephemeral_secs,
                },
                MessageKind::Location { name, latitude, longitude } => {
                    BackendCommand::SendLocation {
                        chat_jid: jid.clone(),
                        send_id: Some(proto_id.clone()),
                        name: name.clone(),
                        latitude: *latitude,
                        longitude: *longitude,
                        ephemeral_secs,
                    }
                }
                MessageKind::Contact { name, phone } => BackendCommand::SendContact {
                    chat_jid: jid.clone(),
                    send_id: Some(proto_id.clone()),
                    name: name.clone(),
                    phone: phone.clone(),
                    ephemeral_secs,
                },
                _ => return false,
            }
        };
        // Dispatch first: flipping the echo to
        // Sending before the dispatch, through the wrapper
        // that discards the outcome, stranded the echo at
        // Sending forever when the dispatch failed. On
        // failure the echo
        // stays Failed in both layers and can be resent again.
        if !self.send_backend_outcome(command) {
            return true;
        }
        if let Some(session) = &mut self.session.live {
            if let Some(entry) = session.messages.get_mut(&chat_id) {
                if let Some((_, m)) = entry.iter_mut().find(|(_, m)| m.id == msg_id) {
                    m.delivery = Some(Delivery::Sending);
                }
            }
            // The retry is a local transition too: the archived
            // row returns to Sending until the retry resolves.
            if let Some(store) = &session.store {
                let _ = store.set_local_delivery(&jid, &proto_id, backend::DeliveryState::Sending);
            }
        }
        self.sync_conversation();
        true
    }
}
