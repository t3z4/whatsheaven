//! Server-reported chat state adoption: the apply_*_changed family, its shared write-through and read-state adoption. Split out of `changed.rs` under the module fences successor-swap pattern (see MODULES.md).

use super::*;

impl crate::state::App {
    /// Applies a disappearing-timer change for one chat, from the local dock action or from a backend DisappearingChanged
    /// event (a change made on another device, or by the other participant). State and archive update either way; the
    /// in-conversation system notice is added only when the value actually changes, which is what keeps the echo of our own
    /// change from announcing itself twice. Applies `f` to a chat's row in the list mirror and to
    /// the detached slot when it holds the same chat: the two places a chat's display state lives, which every
    /// server-reported chat change below must land on together or the open conversation and the list would disagree.
    pub(crate) fn mutate_mirror_chat(&mut self, chat_id: u64, f: impl Fn(&mut Chat)) {
        if let Some(c) = self.chatlist.chats.iter_mut().find(|c| c.id == chat_id) {
            f(c);
        }
        if let Some(c) = self.conversation.detached_chat.as_mut().filter(|c| c.id == chat_id) {
            f(c);
        }
    }

    pub(crate) fn apply_disappearing_changed(&mut self, chat_id: u64, duration_secs: u32) {
        let current = self
            .chatlist
            .chats
            .iter()
            .find(|c| c.id == chat_id)
            .map(|c| c.ephemeral_secs)
            .unwrap_or(0);
        self.set_ephemeral_state(chat_id, duration_secs);
        if current != duration_secs {
            self.push_system_notice(
                chat_id,
                &crate::extras::disappearing_notice_text(duration_secs),
            );
        }
    }

    /// Sets a chat's disappearing-timer state (mirror and
    /// archive) without any in-stream announcement. The state
    /// half of [`App::apply_disappearing_changed`], shared with
    /// the DisappearingTimerFailed rollback, which must restore
    /// the previous timer quietly: the announcement the
    /// optimistic apply posted belongs to the failed change,
    /// and a second one would claim a change that never
    /// happened.
    pub(crate) fn set_ephemeral_state(&mut self, chat_id: u64, duration_secs: u32) {
        self.mutate_mirror_chat(chat_id, |c| c.ephemeral_secs = duration_secs);
        self.persist_chat_row(chat_id);
    }

    /// Applies a mute change the server reported (a mute or
    /// unmute done on another device, or the account state from
    /// a full sync). The reported value wins over the local
    /// mirror unconditionally, including over an optimistic
    /// local toggle whose backend command failed: this event is
    /// the reconciliation path for mute, the counterpart of
    /// DisappearingChanged for the timer. State and archive
    /// update either way. A mute set from this client does not
    /// wait for this event; it applies through apply_chat_action
    /// at once.
    pub(crate) fn apply_mute_changed(&mut self, chat_id: u64, muted: bool, mute_until: i64) {
        // The end counts only while the chat is muted; a past
        // end with muted = false is how a lapsed timed mute
        // reconciles, and the field clears with the flag.
        let until =
            if muted && mute_until > 0 { u64::try_from(mute_until).unwrap_or(0) } else { 0 };
        self.mutate_mirror_chat(chat_id, |c| {
            c.muted = muted;
            c.mute_until = until;
        });
        self.persist_chat_row(chat_id);
    }

    /// Applies a pin change the server reported (a pin or unpin
    /// done on another device, or the account state from a full
    /// sync). The reported value wins over the local mirror
    /// unconditionally, including over an optimistic local
    /// toggle whose backend command failed: this event is the
    /// reconciliation path for pin, the counterpart of
    /// MuteChanged for mute. State and archive update either
    /// way; the pinned-first list order reads the field at
    /// render time, so no re-sort is needed here. A pin set
    /// from this client does not wait for this event; it
    /// applies through apply_chat_action at once.
    pub(crate) fn apply_pin_changed(&mut self, chat_id: u64, pinned: bool) {
        // The pin drives the pinned-first partition of every
        // filtered view, so a flip is a roster change;
        // a report restating the current pin is not.
        let flipped = self
            .chatlist
            .chats
            .iter()
            .find(|c| c.id == chat_id)
            .is_some_and(|c| c.pinned != pinned);
        self.mutate_mirror_chat(chat_id, |c| c.pinned = pinned);
        if flipped {
            if let Some(session) = &mut self.session.live {
                session.note_roster_change();
            }
        }
        self.persist_chat_row(chat_id);
    }

    /// Applies an archive change the server reported (an
    /// archive or unarchive done on another device, or the
    /// account state from a full sync). The reported value wins
    /// over the local mirror unconditionally, including over an
    /// optimistic local toggle whose backend command failed:
    /// this event is the reconciliation path for archive, the
    /// counterpart of MuteChanged for mute. State and archive
    /// update either way; the list filters read the field at
    /// render time, so an archived chat leaves the main list
    /// views (and an unarchived one returns) exactly as with a
    /// local archive action. An archive set from this client
    /// does not wait for this event; it applies through
    /// apply_chat_action at once.
    pub(crate) fn apply_archive_changed(&mut self, chat_id: u64, archived: bool) {
        // The archived flag decides which views the chat
        // belongs to, so a flip is a roster change;
        // a report restating the current state is not.
        let flipped = self
            .chatlist
            .chats
            .iter()
            .find(|c| c.id == chat_id)
            .is_some_and(|c| c.archived != archived);
        self.mutate_mirror_chat(chat_id, |c| c.archived = archived);
        if flipped {
            if let Some(session) = &mut self.session.live {
                session.note_roster_change();
            }
        }
        self.persist_chat_row(chat_id);
    }

    /// Applies a confirmed lock-state change (own echo,
    /// another device, or the link-time import) to the mirror
    /// and the archive: the one writer for the flag outside
    /// the optimistic apply and its rollback.
    pub(crate) fn apply_lock_changed(&mut self, chat_id: u64, locked: bool) {
        // The locked flag decides which views the chat belongs
        // to, so a flip is a roster change; a report
        // restating the current state is not.
        let flipped = self
            .chatlist
            .chats
            .iter()
            .find(|c| c.id == chat_id)
            .is_some_and(|c| c.locked != locked);
        self.mutate_mirror_chat(chat_id, |c| c.locked = locked);
        if flipped {
            if let Some(session) = &mut self.session.live {
                session.note_roster_change();
            }
        }
        self.persist_chat_row(chat_id);
    }

    /// Puts the lock flag back after a lock action failed:
    /// the change never reached the server, so the snapshot
    /// value is the truth again, in the mirror and the
    /// archive alike.
    pub(crate) fn restore_lock_action(&mut self, chat_id: u64, was_locked: bool) {
        // A rollback that flips the flag back is a roster
        // change like the change it undoes.
        let mut flipped = false;
        if let Some(c) = self.chatlist.chats.iter_mut().find(|c| c.id == chat_id) {
            flipped = c.locked != was_locked;
            c.locked = was_locked;
        }
        if flipped {
            if let Some(session) = &mut self.session.live {
                session.note_roster_change();
            }
        }
        if let Some(c) = self.conversation.detached_chat.as_mut().filter(|c| c.id == chat_id) {
            c.locked = was_locked;
        }
        self.persist_chat_row(chat_id);
    }

    /// Applies a star change the server reported (a star or
    /// unstar done on another device, or the account state from
    /// a full sync). The reported value wins over the local
    /// mirror unconditionally, exactly as a local toggle would
    /// land it, minus the backend command: the session mirror
    /// flips, and the flag write-through (`set_live_flag`)
    /// updates the session flag map and the archive row. Two
    /// layers protect the value from uninformed arrival
    /// upserts: while the message's flag-map entry survives,
    /// an upsert resolves its flags from that map; once the
    /// retention trim has drained the entry, the store floors
    /// a rewrite's flag word at the stored word, so an upsert
    /// carrying no word for the row cannot clear its bits
    /// either. A star set from this client does
    /// not wait for this event; it applies through the
    /// composer's toggle at once.
    pub(crate) fn apply_star_changed(
        &mut self,
        chat_id: u64,
        msg_id: u64,
        protocol_id: &str,
        starred: bool,
    ) {
        // The protocol-id bookkeeping an upsert would have done,
        // so the flag write-through below finds the archive row
        // even for a message this session has not re-upserted.
        self.session.protocol_ids.insert(msg_id, protocol_id.to_owned());
        // A server report settles any star change of mine still
        // pending for this message: the reported state is the
        // state now, whether it confirms my change or supersedes
        // it, so nothing remains to roll back.
        self.conversation.pending_stars.remove(&msg_id);
        if let Some(entry) = self.session.live.as_mut().and_then(|s| s.messages.get_mut(&chat_id)) {
            for (_, m) in entry.iter_mut() {
                if m.id == msg_id {
                    m.starred = starred;
                }
            }
        }
        self.set_live_flag(chat_id, msg_id, store::FLAG_STARRED, starred);
        if self.chatlist.selected_chat == chat_id {
            self.sync_conversation();
        }
    }

    /// Restores the pin state a refused pin change started
    /// from (see [`BackendEvent::PinFailed`]): the mirror flips
    /// back and the flag write-through updates the session flag
    /// map and the archive row, exactly how `apply_star_changed`
    /// lands a star rollback, minus any backend command (the
    /// change being undone never reached the server).
    pub(crate) fn apply_pin_restored(
        &mut self,
        chat_id: u64,
        msg_id: u64,
        protocol_id: &str,
        pinned: bool,
    ) {
        // The protocol-id bookkeeping an upsert would have done,
        // so the flag write-through below finds the archive row.
        self.session.protocol_ids.insert(msg_id, protocol_id.to_owned());
        if let Some(entry) = self.session.live.as_mut().and_then(|s| s.messages.get_mut(&chat_id)) {
            for (_, m) in entry.iter_mut() {
                if m.id == msg_id {
                    m.pinned = pinned;
                }
            }
        }
        self.set_live_flag(chat_id, msg_id, store::FLAG_PINNED_MESSAGE, pinned);
        if self.chatlist.selected_chat == chat_id {
            self.sync_conversation();
        }
    }

    /// Applies a pin state the server reported (a pin made on
    /// another device, or by another member): the mirror flips
    /// and the flag write-through persists it, the same landing
    /// a rollback takes. Nothing of mine is in flight for
    /// someone else's pin, so no pending entry is involved.
    pub(crate) fn apply_server_pin_changed(
        &mut self,
        chat_jid: &str,
        protocol_id: &str,
        pinned: bool,
    ) {
        let chat_id = jid_id(chat_jid);
        // The message is in this chat's rows: walk them
        // (bounded by the retention window) and check each
        // row's binding, instead of scanning the whole binding
        // map, which holds an entry per filed message.
        let mirrored = self.session.live.as_ref().and_then(|s| {
            s.messages.get(&chat_id).and_then(|rows| {
                rows.iter()
                    .find(|(_, m)| {
                        self.session.protocol_ids.get(&m.id).is_some_and(|p| p == protocol_id)
                    })
                    .map(|(_, m)| m.id)
            })
        });
        // A message outside the mirror (the seed skipped it, or
        // the trim slid past it) has no row to find, but the pin
        // still has to reach the archive row: fall back to the
        // canonical ID and record the binding, the bookkeeping
        // the other settled verbs do, so the flag write-through
        // below resolves instead of silently skipping the store
        // write. Without this the message paged in
        // later rendered unpinned while pinned everywhere else.
        let msg_id = mirrored.unwrap_or_else(|| message_id(chat_jid, protocol_id));
        self.session.protocol_ids.insert(msg_id, protocol_id.to_owned());
        if let Some(entry) = self.session.live.as_mut().and_then(|s| s.messages.get_mut(&chat_id)) {
            for (_, m) in entry.iter_mut() {
                if m.id == msg_id {
                    m.pinned = pinned;
                }
            }
        }
        self.set_live_flag(chat_id, msg_id, store::FLAG_PINNED_MESSAGE, pinned);
        if self.chatlist.selected_chat == chat_id {
            self.sync_conversation();
        }
    }

    /// Applies a keep change for a disappearing message, from
    /// any source: my own toggle, a MessageKept report (a keep
    /// made on another device), or a KeepFailed rollback. One
    /// path for all three, like apply_star_changed: the mirror
    /// flips and the flag write-through persists it, which is
    /// also what protects the value from uninformed arrival
    /// upserts. A server report settles any pending change of
    /// mine for the message.
    pub(crate) fn apply_keep_changed(
        &mut self,
        chat_id: u64,
        msg_id: u64,
        protocol_id: &str,
        kept: bool,
    ) {
        self.session.protocol_ids.insert(msg_id, protocol_id.to_owned());
        self.conversation.pending_keeps.remove(&msg_id);
        let mut expires_at = 0;
        if let Some(entry) = self.session.live.as_mut().and_then(|s| s.messages.get_mut(&chat_id)) {
            for (_, m) in entry.iter_mut() {
                if m.id == msg_id {
                    m.kept = kept;
                    expires_at = m.expires_at;
                }
            }
        }
        // The ephemeral index follows the keep: a
        // kept message leaves it, an un-kept one rejoins it.
        // The sweep also verifies against the mirror, so this
        // is promptness, not the only line of defense.
        if let Some(session) = &mut self.session.live {
            if kept {
                session.drop_ephemeral_entry(chat_id, msg_id, expires_at);
            } else {
                session.seed_ephemeral(chat_id, msg_id, expires_at);
            }
        }
        self.set_live_flag(chat_id, msg_id, store::FLAG_KEPT, kept);
        if self.chatlist.selected_chat == chat_id {
            self.sync_conversation();
        }
    }

    /// Writes one chat's archive row from the mirror, so the
    /// stored row carries the state the list shows. For mirror
    /// changes that arrive without a chat upsert of their own
    /// (the unread badge an incoming message raised), whose own
    /// write-through would otherwise never happen. Inside an
    /// event batch the write defers to the flush, which writes
    /// the row from the mirror's final state in the batch's one
    /// transaction instead of one commit per event.
    pub(crate) fn persist_chat_row(&mut self, chat_id: u64) {
        if self.session.event_batch.active {
            self.session.event_batch.chat_rows_dirty.insert(chat_id);
            return;
        }
        if let Some(session) = &self.session.live {
            if let (Some(store), Some(jid)) = (&session.store, session.jids.get(&chat_id)) {
                if let Some(chat) = self.chatlist.chats.iter().find(|c| c.id == chat_id) {
                    let ts = session.times.get(&chat_id).copied().unwrap_or(0);
                    let _ = store.upsert_chat(&self.chat_row_to_live(chat, jid, ts));
                }
            }
        }
    }

    /// Applies a read-state change the server reported (a chat
    /// marked read or unread on another device, or the account
    /// state from a full sync). State adoption only, in both
    /// directions: the mirror and the archive take the reported
    /// state, and nothing is ever sent from here. A remote read
    /// in particular must not produce read receipts from this
    /// client (the other device already sent them), so the
    /// chat's pending receipt queue is dropped, not flushed:
    /// those messages are read, and a later local engagement
    /// finds nothing left to mark. A remote mark-as-unread
    /// adopts the reported count, floored at one: the chat IS
    /// unread, so a zero badge would hide the state the server
    /// just asserted.
    /// App-state arrivals are sync activity too (QC1614-A0-5
    /// W3): while a catch-up is running they hold the sync row,
    /// exactly as a history chunk does.
    pub(crate) fn stamp_sync_activity(&mut self) {
        if let Some(session) = &mut self.session.live {
            if session.syncing {
                session.sync_last_activity = Some(std::time::Instant::now());
            }
        }
    }

    /// The mention badge one chat's unread tail supports,
    /// derived from the session mirror: among the chat's last
    /// `unread` incoming rows, the ones whose filed mention
    /// list names the account holder. `None` while the count
    /// cannot be known: the account's own addresses are not
    /// known yet (a real session before its own-profile
    /// read-back lands), or the mirror holds none of the
    /// chat's rows. A zero unread is always derivable: the
    /// tail is empty, so the badge is zero.
    pub(crate) fn derive_chat_mentions(&self, chat_id: u64, unread: u32) -> Option<u32> {
        if unread == 0 {
            return Some(0);
        }
        let own = self.own_jids();
        if own.is_empty() {
            return None;
        }
        let session = self.session.live.as_ref()?;
        let rows = session.messages.get(&chat_id)?;
        let mut tail = 0u32;
        let mut count = 0u32;
        for (_, m) in rows.iter().rev() {
            if tail >= unread {
                break;
            }
            if m.is_mine() {
                continue;
            }
            tail += 1;
            if session
                .message_mentions
                .get(&m.id)
                .is_some_and(|ms| mentions_include(ms, &own))
            {
                count += 1;
            }
        }
        Some(count)
    }

    /// Re-derives every listed chat's mention badge from its
    /// unread tail. The landing points are the ones where a
    /// tail becomes derivable or the account's addresses
    /// become known: the archive install finishing (the
    /// seeded tails are in the mirror; the chat rows were
    /// installed with the conversion's zero) and the
    /// own-profile read-back landing. A chat whose tail
    /// cannot be derived keeps the badge it carries.
    pub(crate) fn refresh_mention_badges(&mut self) {
        let ids: Vec<u64> = self.chatlist.chats.iter().map(|c| c.id).collect();
        for chat_id in ids {
            let unread =
                self.chatlist.chats.iter().find(|c| c.id == chat_id).map_or(0, |c| c.unread);
            if let Some(derived) = self.derive_chat_mentions(chat_id, unread) {
                self.mutate_mirror_chat(chat_id, |c| c.mentions = derived);
            }
        }
    }

    pub(crate) fn apply_chat_read_changed(&mut self, chat_id: u64, read: bool, unread_count: u32) {
        let unread = if read { 0 } else { unread_count.max(1) };
        // The unread count is the Unread filter's input, so a
        // count that actually moves is a roster change:
        // a chat read elsewhere must leave the
        // Unread view, and one marked unread must enter it.
        let moved = self
            .chatlist
            .chats
            .iter()
            .find(|c| c.id == chat_id)
            .is_some_and(|c| c.unread != unread);
        self.mutate_mirror_chat(chat_id, |c| {
            c.unread = unread;
            // The mention badge lives and dies with the
            // unread tail: a read clears it outright, and an
            // adopted unread count caps it, because the tail
            // it counts cannot be longer than the count
            // itself (the core model's invariant).
            c.mentions = if read { 0 } else { c.mentions.min(unread) };
        });
        if moved {
            if let Some(session) = &mut self.session.live {
                session.note_roster_change();
            }
        }
        if read {
            self.session.unread_live.remove(&chat_id);
        }
        self.persist_chat_row(chat_id);
    }

    /// Adopts a read the account holder made on another
    /// device, reported by a self receipt naming the messages
    /// it covered. This is the live counterpart of
    /// [`App::apply_chat_read_changed`]: the app-state path
    /// carries explicit mark-as-read actions and full syncs,
    /// but an ordinary read on the phone or WhatsApp Web
    /// reaches companion devices as a self receipt, and
    /// before this adoption the receipt path applied it only
    /// to outgoing ticks, so the badge never moved. The
    /// named incoming messages are read: they leave the
    /// pending receipt queue (this client must never receipt
    /// them itself; the other device already sent the
    /// receipts) and the badge drops by the number of them
    /// it still carries. A read is a prefix in WhatsApp:
    /// opening a chat reads everything up to the newest
    /// message read, so this session's queued messages at or
    /// below the newest named message's timestamp are
    /// adopted too, while anything that arrived after the
    /// read keeps its unread state. A named message no
    /// longer held locally cannot be resolved, so it is not
    /// counted; the history and app-state syncs remain the
    /// backstop for it. Nothing is sent from here.
    pub(crate) fn apply_self_read_receipt(&mut self, chat_id: u64, message_ids: &[String]) {
        // Resolve the chat's known messages as (protocol ID,
        // timestamp, from_me): the session mirror when it
        // holds the chat, the archive otherwise (a chat whose
        // badge was seeded before this session may never have
        // been opened here, but its rows are on disk).
        let mut known: Vec<(String, i64, bool)> = Vec::new();
        // The same resolution, protocol ID to numeric ID: the
        // mention adoption below reads the session's filed
        // mention lists, which are keyed by numeric ID.
        let mut pid_numeric: std::collections::HashMap<String, u64> =
            std::collections::HashMap::new();
        if let Some(session) = &self.session.live {
            if let Some(rows) = session.messages.get(&chat_id) {
                known = rows
                    .iter()
                    .filter_map(|(ts, m)| {
                        self.session.protocol_ids.get(&m.id).map(|pid| {
                            pid_numeric.insert(pid.clone(), m.id);
                            (pid.clone(), *ts, m.is_mine())
                        })
                    })
                    .collect();
            }
            if known.is_empty() {
                if let (Some(store), Some(jid)) = (&session.store, session.jids.get(&chat_id)) {
                    if let Ok(rows) = store.messages(jid) {
                        known = rows
                            .into_iter()
                            .map(|(m, _flags)| {
                                pid_numeric
                                    .insert(m.id.clone(), message_id(&m.chat_jid, &m.id));
                                (m.id, m.timestamp, m.from_me)
                            })
                            .collect();
                    }
                }
            }
        }
        if known.is_empty() {
            return;
        }
        let named: std::collections::HashSet<&str> =
            message_ids.iter().map(String::as_str).collect();
        let mut cleared: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut watermark: Option<i64> = None;
        for (pid, ts, from_me) in &known {
            if !from_me && named.contains(pid.as_str()) {
                cleared.insert(pid.clone());
                watermark = Some(watermark.map_or(*ts, |w: i64| w.max(*ts)));
            }
        }
        // The prefix leg: queued messages at or below the
        // watermark were read in the same action on the other
        // device, whether or not the receipt named them.
        if let Some(watermark) = watermark {
            if let Some(queue) = self.session.unread_live.get(&chat_id) {
                let by_pid: std::collections::HashMap<&str, i64> =
                    known.iter().map(|(pid, ts, _)| (pid.as_str(), *ts)).collect();
                for pid in queue {
                    if !cleared.contains(pid)
                        && by_pid.get(pid.as_str()).is_some_and(|ts| *ts <= watermark)
                    {
                        cleared.insert(pid.clone());
                    }
                }
            }
        }
        // A self receipt can be redelivered (offline receipts
        // are replayed on reconnect) or overlap a read this
        // session already adopted. Count each message once per
        // session: a replay names messages whose badge share
        // was already subtracted, and subtracting again would
        // eat the badge of newer unreads and persist the
        // understated count.
        cleared.retain(|pid| self.session.self_read_adopted.insert((chat_id, pid.clone())));
        if cleared.is_empty() {
            return;
        }
        if let Some(queue) = self.session.unread_live.get_mut(&chat_id) {
            queue.retain(|pid| !cleared.contains(pid));
            if queue.is_empty() {
                self.session.unread_live.remove(&chat_id);
            }
        }
        let cleared_count = u32::try_from(cleared.len()).unwrap_or(u32::MAX);
        // The mention share of what was cleared: the badge
        // drops by the cleared messages that mention the
        // account, resolved through the session's filed
        // mention lists. Counted after the dedupe retain
        // above, so a redelivered receipt cannot subtract
        // the same mention twice.
        let own = self.own_jids();
        let mentions_cleared = cleared
            .iter()
            .filter(|pid| {
                pid_numeric
                    .get(pid.as_str())
                    .and_then(|numeric| {
                        self.session.live.as_ref().and_then(|s| s.message_mentions.get(numeric))
                    })
                    .is_some_and(|ms| mentions_include(ms, &own))
            })
            .count();
        let mentions_cleared = u32::try_from(mentions_cleared).unwrap_or(u32::MAX);
        let old = self.chatlist.chats.iter().find(|c| c.id == chat_id).map_or(0, |c| c.unread);
        let new = old.saturating_sub(cleared_count);
        let old_mentions =
            self.chatlist.chats.iter().find(|c| c.id == chat_id).map_or(0, |c| c.mentions);
        let new_mentions = old_mentions.saturating_sub(mentions_cleared);
        if new != old || new_mentions != old_mentions {
            self.mutate_mirror_chat(chat_id, |c| {
                c.unread = new;
                c.mentions = new_mentions;
            });
            if new != old {
                if let Some(session) = &mut self.session.live {
                    session.note_roster_change();
                }
            }
            self.persist_chat_row(chat_id);
        }
    }
}
