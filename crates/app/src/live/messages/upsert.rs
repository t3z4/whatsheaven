//! The message upsert: filing one incoming or echoed message into the mirror, the archive and the open conversation. Split out of `messages.rs` under the module fences successor-swap pattern (see MODULES.md).

use super::*;

impl crate::state::App {
    /// Applies one backend message upsert. Returns true only when
    /// the upsert pushed a genuinely new incoming message (not an
    /// echo replacement and not a re-upsert of a known id).
    pub(crate) fn apply_message_upsert(&mut self, live: &LiveMessage) -> bool {
        if live.chat_jid == "status@broadcast" {
            // A status post is not a message in a conversation
            // (the backend drops these at translation; this is
            // the same rule at the app boundary, so no source
            // can file one as a fake DM): no mirror row, no
            // archive write, no unread, no notification. The
            // Updates feed round owns received statuses.
            return false;
        }
        if live.chat_jid.ends_with("@broadcast") {
            // A broadcast list message is not a conversation
            // message either (the backend drops these at
            // translation; the same rule at the app boundary):
            // broadcast lists are not openable conversations
            // on a linked device, so nothing files, archives,
            // or notifies for one.
            return false;
        }
        let chat_id = jid_id(&live.chat_jid);
        // The chat's activity stamp before this upsert records
        // the message's own: the chat list sorts on the stamp,
        // so an upsert that moves it can reorder the list even
        // when the row's display fields end up unchanged, which
        // makes it a roster change. Read now, before
        // the session block below overwrites it.
        let prev_activity = self.session.live.as_ref().and_then(|s| s.times.get(&chat_id).copied());
        // Set inside the session block when this upsert pushes a
        // genuinely new incoming message (not an echo replacement,
        // not a re-upsert of a known id): the OS notification queue
        // below consumes it, so notifications can never double-fire
        // on edits, stars or receipt-driven re-upserts.
        let mut new_incoming = false;
        // Set inside the session block when the archive write
        // for this upsert fails: the notice that reports it
        // needs `self`, which the session borrow holds, so the
        // surfacing happens after the block closes (below).
        let mut archive_write_error = None;
        // Whether this message's unread state is already counted
        // by its chat's history seed (see the badge increment
        // below): a history-marked message in a seeded chat.
        let counted_in_seed = live.from_history
            && self.session.live.as_ref().is_some_and(|s| s.seeded_unread.contains(&chat_id));
        // Whether the placed row is a tombstone, carried out
        // of the placement block for the preview legs below
        let mut placed_deleted = false;
        if let Some(session) = &mut self.session.live {
            let msg_id = message_id(&live.chat_jid, &live.id);
            if let Some(server_id) = live.server_id {
                session.server_ids.insert((chat_id, server_id), msg_id);
            }
            if let Some(reference) = &live.photo_ref {
                session.photo_refs.insert(msg_id, reference.clone());
            }
            if let Some(reference) = &live.voice_ref {
                session.voice_refs.insert(msg_id, reference.clone());
            }
            if let Some(reference) = &live.video_ref {
                session.video_refs.insert(msg_id, reference.clone());
            }
            if let Some(thumb) = &live.video_thumbnail {
                session.put_video_thumb(msg_id, thumb.clone());
            }
            if let Some(reference) = &live.poster_ref {
                session.poster_refs.insert(msg_id, reference.clone());
            }
            if let (Some(w), Some(h)) = (live.video_width, live.video_height) {
                session.video_dims.insert(msg_id, (w, h));
            }
            if let Some(reference) = &live.sticker_ref {
                session.sticker_refs.insert(msg_id, reference.clone());
            }
            if let Some(thumb) = &live.photo_thumbnail {
                session.put_photo_thumb(msg_id, thumb.clone());
            }
            if let Some(reference) = &live.document_ref {
                session.document_refs.insert(msg_id, reference.clone());
            }
            if let Some(thumb) = &live.document_thumbnail {
                session.document_thumbs.insert(msg_id, thumb.clone());
            }
            if live.gif_playback {
                session.gif_videos.insert(msg_id);
            }
            if live.sticker_animated || live.sticker_lottie {
                session.sticker_anim.insert(msg_id, (live.sticker_animated, live.sticker_lottie));
            }
            if let Some(thumb) = &live.sticker_thumbnail {
                session.sticker_thumbs.insert(msg_id, thumb.clone());
            }
            if let Some(thumb) = &live.location_thumbnail {
                session.location_thumbs.insert(msg_id, thumb.clone());
            }
            if let Some(thumb) = live.link_preview.as_ref().and_then(|p| p.thumbnail.as_ref()) {
                session.preview_thumbs.insert(msg_id, thumb.clone());
            }
            if live.view_once {
                session.view_once_ids.insert(msg_id);
            }
            if let (Some(jid), Some(name)) = (&live.sender_jid, &live.sender_verified_name) {
                session.verified_names.insert(jid.clone(), name.clone());
                session.verified_checked.insert(jid.clone());
            }
            if let (Some(jid), Some(level)) = (&live.sender_jid, &live.sender_verified_level) {
                session.verified_levels.insert(jid.clone(), level.clone());
            }
            if !live.mentions.is_empty() {
                session.message_mentions.insert(msg_id, live.mentions.clone());
            }
            // The sender's resolved name joins the name
            // directory under the sender's JID and under every
            // counterpart form the session knows for them,
            // so a mention of this sender
            // resolves under whichever form it carries.
            if let (Some(jid), Some(name)) = (&live.sender_jid, &live.sender) {
                if !name.is_empty() && !is_unresolved_identifier(name) {
                    session.insert_name_all_forms(jid, name);
                }
            }
            let mut flags = session.flags.get(&msg_id).copied().unwrap_or(0);
            if live.starred {
                flags |= store::FLAG_STARRED;
            }
            if live.pinned {
                flags |= store::FLAG_PINNED_MESSAGE;
            }
            // Keep state lives only in the archive's flag
            // word: a backend copy never carries it, so when
            // the resolved word lacks the keep bit (the
            // session map has no entry for this message, or
            // only a partial one: a server star or pin report
            // for an unmirrored message creates an entry
            // holding just that bit), a re-upsert of a kept
            // disappearing message would place it as unkept
            // with its own past expiry and the expiry tick
            // would delete the archive row the store's own
            // expiry pass exempts (items 101/103). Fold the
            // stored keep bit in.
            if flags & store::FLAG_KEPT == 0 && live.expires_at != 0 {
                if let Some(store) = &session.store {
                    if let Ok(stored) = store.message_flags(&live.chat_jid, &live.id) {
                        flags |= stored & store::FLAG_KEPT;
                    }
                }
            }
            // The deleted bit folds the same way:
            // a message revoked in a previous session carries
            // its tombstone only in the archive's flag word,
            // so a re-upsert whose session entry is absent or
            // partial would otherwise place the row live and
            // quote its body in the preview again.
            if flags & store::FLAG_DELETED == 0 {
                if let Some(store) = &session.store {
                    if let Ok(stored) = store.message_flags(&live.chat_jid, &live.id) {
                        flags |= stored & store::FLAG_DELETED;
                    }
                }
            }
            // A server copy already carrying the state a pending
            // star or pin change was aiming at settles that
            // change: the backend accepted it, so a failure
            // report arriving later for it must not roll anything
            // back. A copy showing neither state settles nothing
            // (it may predate the change). No event reports a
            // message pin adopted elsewhere, so this adoption is
            // the pin's only confirmation path.
            if live.starred && self.conversation.pending_stars.get(&msg_id) == Some(&false) {
                self.conversation.pending_stars.remove(&msg_id);
            }
            if live.pinned && self.conversation.pending_pins.get(&msg_id) == Some(&false) {
                self.conversation.pending_pins.remove(&msg_id);
            }
            if flags != session.flags.get(&msg_id).copied().unwrap_or(0) {
                if flags == 0 {
                    // Same rule as `set_live_flag`: the flag map
                    // holds only messages that carry flags.
                    session.flags.remove(&msg_id);
                } else {
                    session.flags.insert(msg_id, flags);
                }
            }
            if session.store.is_some() {
                if self.session.event_batch.active {
                    // Deferred to the batch flush, which writes
                    // every queued upsert in one transaction; the
                    // flags are resolved there, not captured here.
                    // A message the flush's own trim drains before
                    // the write step resolves from the trim's
                    // flag snapshot instead.
                    self.session.event_batch.store_writes.push(live.clone());
                } else if let Some(store) = &session.store {
                    if let Err(error) = store.upsert_message(live, flags) {
                        archive_write_error = Some(error);
                    }
                }
            }
            session.jids.entry(chat_id).or_insert_with(|| live.chat_jid.clone());
            // Monotonic, like the archive's stamp and the
            // chat upsert's (see apply_chat_upsert): filing
            // an older message must not move the stamp back.
            let stamp = prev_activity.map_or(live.timestamp, |prev| prev.max(live.timestamp));
            session.times.insert(chat_id, stamp);
            // One position lookup serves the poll merge, the
            // delivery merge and the placement below: scanning
            // the chat's vec separately for each would make
            // filing a history burst quadratic per chat. Nothing
            // mutates the vec between here and the
            // placement, so the position stays valid.
            let mut existing_pos = session.message_position(chat_id, msg_id);
            // The synthetic ID of a Failed echo bound to this
            // upsert's protocol ID, when one exists: the send
            // was reported failed (unconfirmed) and this upsert
            // is the evidence it landed after all, so the echo
            // reconciles with this row instead of duplicating
            // it. Found by walking this chat's rows (bounded by
            // the retention window) and checking the rare Failed
            // rows against the binding map: the map itself holds
            // an entry per filed message, so scanning IT per
            // outgoing upsert made filing a burst quadratic in
            // the map's size.
            let failed_bound_id: Option<u64> = if live.from_me {
                session.messages.get(&chat_id).and_then(|rows| {
                    rows.iter()
                        .filter(|(_, m)| m.delivery == Some(Delivery::Failed) && m.is_mine())
                        .find(|(_, m)| {
                            self.session.protocol_ids.get(&m.id).is_some_and(|p| p == &live.id)
                        })
                        .map(|(_, m)| m.id)
                })
            } else {
                None
            };
            // Duplicate collapse: the confirmed row for this
            // protocol ID is already filed (existing_pos), and a
            // Failed echo bound to the same ID still sits under
            // its synthetic ID. The echo is the same message in
            // an unconfirmed state, so it goes; the index is
            // rebuilt over the final vec and the confirmed row's
            // position is looked up again on the rebuilt index.
            if existing_pos.is_some() {
                if let Some(bound_id) = failed_bound_id.filter(|bound_id| *bound_id != msg_id) {
                    let dup_pos = session.messages.get(&chat_id).and_then(|rows| {
                        rows.iter().position(|(_, m)| {
                            m.id == bound_id && m.delivery == Some(Delivery::Failed) && m.is_mine()
                        })
                    });
                    if let Some(dup_pos) = dup_pos {
                        let removed =
                            session.messages.get_mut(&chat_id).map(|rows| rows.remove(dup_pos));
                        if let Some((_, removed_msg)) = removed {
                            session.note_ephemeral(
                                chat_id,
                                removed_msg.id,
                                removed_msg.expires_at,
                                0,
                            );
                            session.rebuild_msg_index(chat_id);
                            Self::retarget_preview_source(
                                &mut self.chatlist.preview_sources,
                                &self.session.sender_jids,
                                chat_id,
                                removed_msg.id,
                                session.messages.get(&chat_id),
                            );
                            existing_pos = session.message_position(chat_id, msg_id);
                        }
                    }
                }
            }
            let entry = session.messages.entry(chat_id).or_default();
            let mut converted = to_message_with_flags(live, flags);
            placed_deleted = super::comment::borrow_comment_quote(&mut converted, entry);
            // A poll creation re-delivered (history sync, a
            // receipt-driven re-upsert) carries zero counts and no
            // ballots: keep the tallies the mirror has already
            // aggregated, the same merge the archive write applies.
            if let MessageKind::Poll { options: new_options, my_votes: new_mine, .. } =
                &mut converted.kind
            {
                if let Some((_, old)) = existing_pos.and_then(|pos| entry.get(pos)) {
                    if let MessageKind::Poll { options: old_options, my_votes: old_mine, .. } =
                        &old.kind
                    {
                        if old_options.len() == new_options.len() {
                            for (new, old_count) in new_options.iter_mut().zip(old_options.iter()) {
                                new.1 = old_count.1;
                            }
                            *new_mine = old_mine.clone();
                        }
                    }
                }
            }
            // Reactions merge like polls: a re-delivered
            // creation (history sync, a receipt-driven
            // re-upsert) carries no reactions, because
            // reactions arrive as their own updates, so letting
            // its empty summary replace the row would erase
            // every reaction the mirror has collected. A copy
            // that states a summary (a channel aggregate) wins;
            // silence keeps the known counts.
            if converted.reactions.is_empty() {
                if let Some((_, old)) = existing_pos.and_then(|pos| entry.get(pos)) {
                    if !old.reactions.is_empty() {
                        converted.reactions = old.reactions.clone();
                    }
                }
            }
            // Delivery merges monotonically across re-upserts,
            // the same discipline as the poll tallies above: a
            // re-delivered copy carries at best the state its
            // payload states, and a Read the receipts already
            // proved must never fall back to a lesser tick.
            if converted.delivery.is_some() {
                if let Some((_, old)) = existing_pos.and_then(|pos| entry.get(pos)) {
                    let rank = |d: Delivery| match d {
                        Delivery::Failed | Delivery::Sending => 0,
                        Delivery::Sent => 1,
                        Delivery::Delivered => 2,
                        Delivery::Read => 3,
                    };
                    if let (Some(new_d), Some(old_d)) = (converted.delivery, old.delivery) {
                        if rank(old_d) > rank(new_d) {
                            converted.delivery = Some(old_d);
                        }
                    }
                }
            }
            // Replace a pending local echo of this outgoing message.
            // Text echoes match on body; media echoes match on kind,
            // because their display bodies legitimately differ
            // between the echo and the backend upsert (a sticker
            // echoes as "Sticker" but upserts as "[sticker]", so
            // body matching could never retire it).
            // Oldest-first, so quick repeats retire in send order.
            let echo_pos = if live.from_me {
                entry.iter().position(|(_, m)| {
                    // A Sending echo retires by content, as
                    // before. A Failed echo retires only when it
                    // is the echo bound to THIS protocol ID: its
                    // failure was unconfirmed, and this upsert is
                    // the confirmation, so the upsert takes its
                    // slot instead of filing a second row.
                    // Comment parentage must match too, or a body match retires the wrong send.
                    (m.delivery == Some(Delivery::Sending)
                        || (Some(m.id) == failed_bound_id && m.delivery == Some(Delivery::Failed)))
                        && m.comment_parent == converted.comment_parent
                        && (m.body == live.body
                            || (!matches!(converted.kind, MessageKind::Text)
                                && std::mem::discriminant(&m.kind)
                                    == std::mem::discriminant(&converted.kind)))
                })
            } else {
                None
            };
            // The delivery state the placement is about to put
            // in the mirror (after the merges above): the batch
            // overlay records it so the flush writes the merged
            // state, not the upsert's rawer copy.
            let placed_delivery = converted.delivery;
            // The expiry the placement is about to put in the
            // mirror, and the one it replaces (the echo's or
            // the previous copy's): the ephemeral index entry
            // follows the swap below.
            let placed_expires = converted.expires_at;
            // The replaced row's expiry (an echo's or a
            // previous copy's), and the echo's own ID when an
            // echo is retired: the index notes are applied
            // after the placement chain, when the entry borrow
            // has ended.
            // The memoized preview source, maintained across the
            // placement below: an absent entry is computed once.
            if let std::collections::hash_map::Entry::Vacant(slot) =
                self.chatlist.preview_sources.entry(chat_id)
            {
                if let Some((ts, m)) = entry.iter().max_by_key(|(ts, _)| *ts) {
                    slot.insert((*ts, m.id, self.session.sender_jids.get(&m.id).cloned()));
                }
            }
            // Rows also arrive by direct append (echoes and system
            // rows via push_message), which no placement maintains
            // the memo for: an appended row stamped at or past the
            // memo's stamp is the selection (last among ties), so
            // adopt it before the judgment below reads the memo.
            let prev_source = match self.chatlist.preview_sources.get(&chat_id).cloned() {
                Some((cts, cid, cjid)) => match entry.last() {
                    Some((lts, lm)) if *lts > cts || (*lts == cts && lm.id != cid) => {
                        Some((*lts, lm.id, self.session.sender_jids.get(&lm.id).cloned()))
                    }
                    _ => Some((cts, cid, cjid)),
                },
                None => None,
            };
            let mut replaced_expires = 0;
            let mut retired_echo: Option<(u64, u64)> = None;
            let mut is_new_push = false;
            if let Some(pos) = existing_pos {
                // The exact-ID row is authoritative: since
                // echoes are filed under the send's protocol
                // ID, the confirming upsert lands here, and a
                // content-matched echo of a different send
                // must not be retired in its place.
                replaced_expires = entry[pos].1.expires_at;
                entry[pos] = (live.timestamp, converted);
            } else if let Some(pos) = echo_pos {
                // The echo's local ID gives its slot to the real
                // message: the index follows the swap, so the
                // slot keeps exactly one faithful entry.
                let echo_msg_id = entry[pos].1.id;
                let echo_expires = entry[pos].1.expires_at;
                entry[pos] = (live.timestamp, converted);
                retired_echo = Some((echo_msg_id, echo_expires));
                if let Some(index) = session.msg_index.get_mut(&chat_id) {
                    index.remove(&echo_msg_id);
                    index.insert(msg_id, pos);
                }
            } else {
                entry.push((live.timestamp, converted));
                is_new_push = true;
                // The push appends without moving any other
                // row, so the new row's position can join the
                // index at once: the next upsert for this chat
                // (a receipt, a redelivery) finds it in O(1)
                // instead of scanning.
                session.msg_index.entry(chat_id).or_default().insert(msg_id, entry.len() - 1);
            }

            new_incoming = is_new_push && !live.from_me;
            if self.session.event_batch.active {
                // Sorted once when the batch finishes. In-batch
                // readers of this vec look messages up by ID or
                // by minimum timestamp, never by position, so the
                // deferral cannot change what they find.
                self.session.event_batch.unsorted_chats.insert(chat_id);
                if let Some(d) = placed_delivery {
                    self.session.event_batch.record_delivery(msg_id, backend_delivery(d));
                }
            } else {
                entry.sort_by_key(|(ts, _)| *ts);
                // The sort may have moved rows: rebuild the
                // chat's position index from the final order
                // (the entry borrow ends here, before the
                // rebuild takes the session again).
                session.rebuild_msg_index(chat_id);
                // The placement may have grown the vec past
                // the retention window: trim after
                // the sort, so the rows that leave are the
                // oldest by position, not by arrival.
                session.trim_chat_window(chat_id, None);
            }
            // The ephemeral index follows the placement: a retired
            // echo's entry goes, the placed message's names its expiry.
            if let Some((echo_msg_id, echo_expires)) = retired_echo {
                session.note_ephemeral(chat_id, echo_msg_id, echo_expires, 0);
            }
            session.note_ephemeral(chat_id, msg_id, replaced_expires, placed_expires);
            // The placed row is the preview's source exactly when
            // it is the row the shared selection names after this
            // placement: a newer stamp, or a tied stamp when the
            // row landed after the old source (a fresh push appends
            // last; a re-upsert of the source, or the retirement
            // of the echo that was the source, keeps the slot).
            let source_after = match prev_source {
                None => (live.timestamp, msg_id, live.sender_jid.clone()),
                Some((cts, cid, cjid)) => {
                    if live.timestamp > cts
                        || (live.timestamp == cts
                            && (is_new_push
                                || cid == msg_id
                                || retired_echo.is_some_and(|(echo_id, _)| echo_id == cid)))
                    {
                        (live.timestamp, msg_id, live.sender_jid.clone())
                    } else if retired_echo.is_some_and(|(echo_id, _)| echo_id == cid) {
                        // The retired echo was the source and the
                        // confirmed row stamps lower: the memo must
                        // name a living row, so it follows the shared
                        // selection instead of keeping the dead entry.
                        // The selection is read here, from the
                        // post-placement mirror, only on this leg:
                        // computing it for every placement made each
                        // upsert scan the chat's whole retained vec,
                        // and a paged chat retains without bound. The
                        // stable sort keeps tied rows in placement
                        // order and the trim drains the oldest.
                        session
                            .messages
                            .get(&chat_id)
                            .and_then(|rows| {
                                rows.iter()
                                    .max_by_key(|(ts, _)| *ts)
                                    .map(|(ts, m)| (*ts, m.id, None))
                            })
                            .unwrap_or((live.timestamp, msg_id, live.sender_jid.clone()))
                    } else {
                        (cts, cid, cjid)
                    }
                }
            };
            self.chatlist.preview_sources.insert(chat_id, source_after);
        }
        // "Keep chats archived" OFF: a new incoming message brings
        // an archived chat back to the main list (WhatsApp's rule).
        if !live.from_me && !self.chatlist.keep_archived {
            let was_archived =
                self.chatlist.chats.iter().find(|c| c.id == chat_id).is_some_and(|c| c.archived);
            if was_archived {
                if let Some(c) = self.chatlist.chats.iter_mut().find(|c| c.id == chat_id) {
                    c.archived = false;
                }
                if self.session.event_batch.active {
                    // The flush writes the row from the mirror,
                    // which already carries the unarchive above.
                    self.session.event_batch.chat_rows_dirty.insert(chat_id);
                } else {
                    let snapshot = self.session.live.as_ref().and_then(|session| {
                        let jid = session.jids.get(&chat_id)?.clone();
                        let ts = session.times.get(&chat_id).copied().unwrap_or(0);
                        let chat = self.chatlist.chats.iter().find(|c| c.id == chat_id)?.clone();
                        Some((chat, jid, ts))
                    });
                    if let (Some((chat, jid, ts)), Some(session)) = (snapshot, &self.session.live) {
                        if let Some(store) = &session.store {
                            let _ = store.upsert_chat(&self.chat_row_to_live(&chat, &jid, ts));
                        }
                    }
                }
            }
        }
        // Keep the chat list preview in step even without a ChatUpsert.
        if !self.chatlist.chats.iter().any(|c| c.id == chat_id) {
            self.apply_chat_upsert(&LiveChat {
                jid: live.chat_jid.clone(),
                title: live.sender.clone().unwrap_or_else(|| "Live chat".to_owned()),
                kind: if live.chat_jid.ends_with("@g.us") {
                    LiveChatKind::Group
                } else if live.chat_jid.ends_with("@newsletter") {
                    LiveChatKind::Channel
                } else {
                    LiveChatKind::Dm
                },
                preview: if placed_deleted {
                    "This message was deleted".to_owned()
                } else {
                    glanceable_text(live)
                },
                preview_sender: if live.chat_jid.ends_with("@g.us") && !live.from_me {
                    live.sender.clone()
                } else {
                    None
                },
                timestamp: live.timestamp,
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
        }
        if let Some(error) = &archive_write_error {
            self.surface_archive_write_failure(error);
        }
        // Protocol-id bookkeeping (receipts, reactions, read marks).
        // Read-by-action: a new incoming message queues for a read
        // receipt even when its chat is the one on screen. Arrival
        // alone never sends the receipt; the queue drains only
        // after a real user action (see `note_read_engagement`).
        let app_msg_id = message_id(&live.chat_jid, &live.id);
        self.session.protocol_ids.insert(app_msg_id, live.id.clone());
        if let Some(jid) = &live.sender_jid {
            self.note_sender_jid(app_msg_id, jid);
        }
        if new_incoming {
            self.session.unread_live.entry(chat_id).or_default().push(live.id.clone());
        }
        // Whether the message mentions the account holder:
        // the wire's mentioned JIDs against the account's own
        // JIDs, device parts aside. Computed once for its two
        // consumers below: the notification planner (a mention
        // is the one exception WhatsApp keeps to its rule that
        // archived chats do not notify) and the chat-list
        // mention badge, which rides the same arrival.
        let mentions_me = new_incoming && mentions_include(&live.mentions, &self.own_jids());
        // Queue the OS notification for a genuinely new incoming
        // message; the per-frame drain applies the user's settings
        // (toggles, mute, preview, focus) before firing. History
        // never queues: a message stamped before this connection
        // came up is first-sync or offline catch-up, and a popup
        // for it would be noise about the past. The fake backend
        // is exempt: its clock is scripted, so the stamp
        // comparison is meaningless there and the demo keeps its
        // previous behavior.
        let history =
            self.session.live.as_ref().is_some_and(|s| {
                !s.fake && crate::notify::is_history(live.timestamp, s.connected_at)
            });
        if new_incoming && !history {
            if let Some(chat) = self.chatlist.chats.iter().find(|c| c.id == chat_id) {
                // Blocked state gates the popup like mute does:
                // the chat itself for a direct chat with a
                // blocked contact, the message's sender inside a
                // group. The server stops delivering a blocked
                // contact's messages, but anything already in
                // flight or synced can still land here.
                let blocked = self.session.blocked_chats.contains(&chat_id)
                    || live
                        .sender_jid
                        .as_deref()
                        .is_some_and(|j| self.session.blocked_chats.contains(&jid_id(j)));
                self.session.pending_notifications.push(crate::notify::NotifyRequest {
                    chat_id,
                    title: chat.title.clone(),
                    kind: chat.kind,
                    muted: chat.muted,
                    blocked,
                    locked: chat.locked,
                    archived: chat.archived,
                    mentions_me,
                    sender: live.sender.clone(),
                    // The queued body is the only text the popup
                    // planner can ever show, so a view-once
                    // message queues its placeholder here: its
                    // caption cannot reach a popup (or the lock
                    // screen) whatever the preview toggle says.
                    body: glanceable_text(live),
                });
            }
        }
        // Whether this upsert moved a field the chat filter
        // reads (the preview for search, the unread count for
        // the Unread filter) or the activity stamp the list
        // order reads: any of those is a roster change,
        // so the filtered views recompute instead of
        // serving positions computed from the old row.
        let mut roster_changed = prev_activity.is_some_and(|prev| prev != live.timestamp);
        let mut preview_moved = false;
        if let Some(chat) = self.chatlist.chats.iter_mut().find(|c| c.id == chat_id) {
            // The preview names the chat's newest message, the
            // same rule the archive's write enforces through
            // its stamp gate: an older message filing late (a
            // replayed history chunk, an on-demand page) must
            // not move it, because the write-through below is
            // stamped with the chat's current activity stamp
            // and would otherwise cement the old preview into
            // the archive past that gate. Newest is judged
            // against the messages the mirror still holds,
            // not against the session's activity stamp: the
            // stamp is monotonic and keeps naming a message
            // a delete has since removed, so an edit of the
            // surviving newest message would never move the
            // preview again. The upsert is the preview's
            // source only when it is the row the removal
            // refresh's own selection would name, the last
            // row among those tied for the newest stamp: an
            // edit of a tied message the preview does not
            // name must not steal the preview from the tied
            // message it does name. The selection is the
            // memoized preview source (maintained at placement
            // and at every removal refresh), so the judgment
            // is O(1) even for paged chats whose mirror holds
            // the whole history; the scan below is only the
            // cold path for a chat whose entry was never set.
            let preview_fresh = match self
                .session
                .live
                .as_ref()
                .and_then(|s| s.messages.get(&chat_id))
            {
                Some(msgs) if !msgs.is_empty() => {
                    let source = match self.chatlist.preview_sources.get(&chat_id) {
                        Some(s) => s.clone(),
                        None => {
                            let s = msgs
                                .iter()
                                .max_by_key(|(ts, _)| *ts)
                                .map(|(ts, m)| (*ts, m.id, None))
                                .unwrap_or((live.timestamp, app_msg_id, live.sender_jid.clone()));
                            self.chatlist.preview_sources.insert(chat_id, s.clone());
                            s
                        }
                    };
                    source.0 == live.timestamp && source.1 == app_msg_id
                }
                _ => prev_activity.is_none_or(|prev| live.timestamp >= prev),
            };
            if preview_fresh {
                preview_moved = true;
                // A tombstone's preview is the placeholder
                // alone, as in both refresh helpers (items
                // 38/56): a re-upsert of a revoked message
                // must not resurrect its body here.
                let new_preview = if placed_deleted {
                    "This message was deleted".to_owned()
                } else {
                    glanceable_text(live)
                };
                let new_time = fmt_time(live.timestamp);
                roster_changed =
                    roster_changed || chat.preview != new_preview || chat.time != new_time;
                chat.preview = new_preview;
                chat.time = new_time;
                // Snippet anatomy for the row: ticks when the
                // latest message is ours, a media label when
                // it is not text.
                chat.preview_mine = live.from_me;
                chat.preview_delivery = if live.from_me {
                    Some(match live.delivery {
                        Some(backend::DeliveryState::Read) => Delivery::Read,
                        Some(backend::DeliveryState::Delivered) => Delivery::Delivered,
                        Some(backend::DeliveryState::Sent) | None => Delivery::Sent,
                        Some(backend::DeliveryState::Sending) => Delivery::Sending,
                        Some(backend::DeliveryState::Failed) => Delivery::Failed,
                    })
                } else {
                    None
                };
                chat.preview_media = if placed_deleted {
                    None
                } else {
                    core::model::PreviewMedia::of(&to_kind(&live.kind))
                };
                // The group prefix follows the placed message
                // like the rest of the anatomy: an
                // upsert with no paired ChatUpsert (an
                // undecryptable placeholder, an own poll, event
                // or forward) otherwise keeps the previous
                // sender's name over the new text, in the row
                // and in the persisted copy.
                if chat.kind == core::model::ChatKind::Group {
                    let new_sender = if live.from_me { None } else { live.sender.clone() };
                    roster_changed = roster_changed || chat.preview_sender != new_sender;
                    chat.preview_sender = new_sender;
                }
            }
            roster_changed = roster_changed || (new_incoming && !counted_in_seed);
            // Only a genuinely new message raises the unread badge;
            // re-upserts (edits, votes, stars) must not. The
            // badge also rises in the currently open chat: under
            // read-by-action the message is not read yet just
            // because it arrived while the screen was open, and it
            // clears when the user acts (see the flush in
            // conversation.rs). A history message in a chat the
            // history payload seeded is already counted by that
            // seed: it files and queues for receipts like any
            // arrival, but the badge must not count it twice
            if new_incoming {
                if !counted_in_seed {
                    // Saturating: a history seed can carry the
                    // wire's own maximum count, and one more
                    // arrival must not wrap the badge back to zero.
                    chat.unread = chat.unread.saturating_add(1);
                }
                // The mention badge rides the same arrival,
                // seeded chats included: the seed's count
                // already holds this message, but the seed
                // never carried a mention count (the chat
                // conversion zeroes it), so the badge counts
                // the message here, once, on its first filing.
                // Clamped to the unread count: the badge never
                // names more messages than the unread tail
                // holds (the core model's invariant).
                if mentions_me {
                    chat.mentions = chat.mentions.saturating_add(1).min(chat.unread);
                }
            }
        }
        // The archive row must carry the badge the mirror now
        // shows: the increment above is the only place the count
        // grows, and the arrival upsert's own row write carries
        // the pre-increment count (merged from the known value,
        // see apply_chat_upsert), so without this write a restart
        // would reload a smaller count than the list showed. An
        // own message that moved the preview needs the same
        // write for the preview itself: its message row is
        // archived either way, but nothing else ever writes
        // the chat row for a send, so a restart would reload
        // the preview the chat had before it. A re-upsert of
        // an incoming message that moves the preview (an edit
        // of the newest message) needs it for the same reason:
        // nothing else writes the chat row for an edit either.
        // Inside a batch the write defers to the flush, like the
        // message rows.
        if new_incoming || preview_moved {
            if self.session.event_batch.active {
                self.session.event_batch.chat_rows_dirty.insert(chat_id);
            } else {
                self.persist_chat_row(chat_id);
            }
        }
        self.sort_live_chats();
        if roster_changed {
            if let Some(session) = &mut self.session.live {
                session.note_roster_change();
            }
        }
        if chat_id == self.chatlist.selected_chat {
            self.sync_conversation();
        }
        new_incoming
    }
}
