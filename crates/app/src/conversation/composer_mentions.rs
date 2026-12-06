//! The composer's fragment choosers' shared caret helpers and
//! the mention chooser: the participant popup that opens over
//! the composer while the draft's caret sits inside an `@`
//! fragment in a group chat. Split out of `composer` under the
//! module fences (the composer file is at its legacy ceiling);
//! the quick-reply chooser still draws in `composer` but reads
//! its caret state through the helpers that live here now.

use super::*;

/// Temp-data key for the composer caret (a character index),
/// written by the field's draw and read by the fragment
/// choosers and their Enter gates.
pub(crate) fn qr_caret_id() -> egui::Id {
    egui::Id::unique("qr_caret")
}

/// Temp-data key for the draft text the quick-reply chooser
/// was dismissed for (Escape): the chooser stays down for
/// exactly that draft and reopens when the draft changes.
pub(crate) fn qr_dismissed_id() -> egui::Id {
    egui::Id::unique("qr_dismissed_draft")
}

/// Temp-data key for the quick-reply chooser's keyboard
/// selection: the prefix it belongs to and the selected row
/// index.
pub(crate) fn qr_selected_id() -> egui::Id {
    egui::Id::unique("qr_selected")
}

/// Temp-data key for a caret placement a chooser pick asks
/// the next draw to apply to the field.
pub(crate) fn qr_pending_cursor_id() -> egui::Id {
    egui::Id::unique("qr_pending_cursor")
}

/// Temp-data key for the draft text the mention chooser was
/// dismissed for (Escape): same discipline as the quick-reply
/// chooser's dismissal, its own key so the two choosers never
/// dismiss each other.
fn mention_dismissed_id() -> egui::Id {
    egui::Id::unique("mention_dismissed_draft")
}

/// Temp-data key for the mention chooser's keyboard
/// selection: the prefix it belongs to and the selected row
/// index.
fn mention_selected_id() -> egui::Id {
    egui::Id::unique("mention_selected")
}

/// The draft up to the caret, the text the fragment choosers
/// read their fragment from: a fragment the caret has moved
/// past is finished, and text after the caret never opens or
/// extends one. Without a known caret the whole draft counts.
pub(crate) fn draft_prefix_at_caret(draft: &str, caret_chars: Option<usize>) -> &str {
    match caret_chars {
        Some(n) => {
            let byte = draft.char_indices().nth(n).map(|(b, _)| b).unwrap_or(draft.len());
            &draft[..byte]
        }
        None => draft,
    }
}

/// One mention chooser row: the participant's avatar disc,
/// their display name and, under it, the number the roster
/// shows for them. The keyboard selection wears the panel-alt
/// step, the same resting highlight the quick-reply rows use.
/// Returns whether the row was clicked.
fn mention_row(
    ui: &mut egui::Ui,
    t: Tokens,
    row: &crate::state::MemberRow,
    photo: Option<egui::TextureId>,
    selected: bool,
) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 52.0), egui::Sense::click());
    if selected {
        ui.painter().rect_filled(
            rect,
            egui::CornerRadius::same(crate::theme::RADIUS_MICRO),
            rgb(t.bg_panel_alt),
        );
    }
    let center = egui::pos2(rect.left() + 27.0, rect.center().y);
    match photo {
        Some(tex) => crate::widgets::paint_photo_avatar(ui.painter(), center, 18.0, tex),
        None => {
            let seed = (row.label.bytes().map(u32::from).sum::<u32>() % 8) as u8;
            crate::widgets::paint_person_avatar(ui.painter(), center, 18.0, &row.label, seed);
        }
    }
    let name = crate::widgets::ellipsize_fit(&row.label, |p| p.chars().count() <= 42);
    let name_y =
        if row.detail.is_some() { rect.top() + 8.0 } else { rect.center().y - crate::theme::TEXT_BODY / 2.0 };
    ui.painter().text(
        egui::pos2(rect.left() + 54.0, name_y),
        egui::Align2::LEFT_TOP,
        &name,
        crate::theme::medium(crate::theme::TEXT_BODY),
        rgb(t.text_primary),
    );
    if let Some(detail) = &row.detail {
        let detail = crate::widgets::ellipsize_fit(detail, |p| p.chars().count() <= 42);
        ui.painter().text(
            egui::pos2(rect.left() + 54.0, rect.top() + 29.0),
            egui::Align2::LEFT_TOP,
            &detail,
            egui::FontId::proportional(crate::theme::TEXT_LABEL),
            rgb(t.text_secondary),
        );
    }
    resp.clicked()
}

impl App {
    /// The mention chooser's open state for the current draft
    /// and caret: the caret prefix, the byte index of the `@`
    /// that opened the fragment, and the roster rows the
    /// fragment matches. `None` whenever the chooser must stay
    /// down: no live session, the open chat is not a group (a
    /// DM has nobody to mention, like native), a comment is
    /// armed (a comment send carries no mentions), a message
    /// edit is in flight, media is staged (the field edits its
    /// caption), the group roster has not landed, the caret is
    /// not inside a fragment, the chooser was dismissed for
    /// this exact draft, or nothing matches. Pure reads, so the
    /// Enter gate at the top of the composer draw and the
    /// chooser draw at its end always agree.
    fn mention_chooser_state(
        &self,
        ctx: &egui::Context,
    ) -> Option<(String, usize, Vec<crate::state::MemberRow>)> {
        if self.session.live.is_none()
            || self.conversation.composer.comment_to.is_some()
            || self.conversation.composer.editing_id.is_some()
            || !self.conversation.composer.staged.is_empty()
        {
            return None;
        }
        let chat = self
            .chatlist
            .chats
            .iter()
            .find(|c| c.id == self.chatlist.selected_chat)?;
        if chat.kind != core::model::ChatKind::Group {
            return None;
        }
        let members = self.panels.groups.live_members.get(&self.chatlist.selected_chat)?;
        if members.is_empty() {
            return None;
        }
        if ctx.data(|d| d.get_temp::<String>(mention_dismissed_id())).as_deref()
            == Some(self.conversation.composer.draft.as_str())
        {
            return None;
        }
        let caret = ctx.data(|d| d.get_temp::<Option<usize>>(qr_caret_id())).flatten();
        let prefix = draft_prefix_at_caret(&self.conversation.composer.draft, caret);
        let (at, fragment) = crate::live::mention_fragment(prefix)?;
        let matches = crate::live::mention_matches(members, fragment, &self.own_jids());
        if matches.is_empty() {
            return None;
        }
        Some((prefix.to_owned(), at, matches))
    }

    /// The mention chooser's keyboard gate, decided from the
    /// draft and caret the previous frame left, mirroring the
    /// quick-reply gate: while the chooser is open, Enter
    /// belongs to it, so the field must not turn the keystroke
    /// into a newline and the send path must not read it as a
    /// send.
    pub(crate) fn mention_gate_open(&self, ctx: &egui::Context) -> bool {
        self.mention_chooser_state(ctx).is_some()
    }

    /// Draws the mention chooser above the composer when its
    /// state is open, and applies a pick: the `@fragment` under
    /// the caret becomes the participant's `@<user>` span plus a
    /// space, the pick is recorded on the composer for the send
    /// path, and the caret placement rides through temp data to
    /// the next draw, the same choreography as the quick-reply
    /// chooser in `composer`.
    pub(crate) fn draw_mention_chooser(
        &mut self,
        ui: &mut egui::Ui,
        full_rect: egui::Rect,
        t: Tokens,
        fmargin: f32,
    ) {
        if self.media.recorder.is_some() {
            return;
        }
        let Some((prefix, at, matches)) = self.mention_chooser_state(ui.ctx()) else {
            return;
        };
        let photos: Vec<Option<egui::TextureId>> = matches
            .iter()
            .map(|row| self.member_avatar_photo(ui.ctx(), &row.address, &row.label))
            .collect();
        let mut selected = {
            let stored = ui.ctx().data(|d| d.get_temp::<(String, usize)>(mention_selected_id()));
            match stored {
                Some((key, idx)) if key == prefix => idx.min(matches.len() - 1),
                _ => 0,
            }
        };
        let (up, down, enter, escape) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter) && !i.modifiers.shift,
                i.key_pressed(egui::Key::Escape),
            )
        });
        if escape {
            // Escape dismisses the chooser for this exact
            // draft; typing on (which changes the draft)
            // reopens it for the new fragment.
            let draft = self.conversation.composer.draft.clone();
            ui.ctx().data_mut(|d| d.insert_temp(mention_dismissed_id(), draft));
            return;
        }
        if down {
            selected = (selected + 1) % matches.len();
        }
        if up {
            selected = (selected + matches.len() - 1) % matches.len();
        }
        ui.ctx().data_mut(|d| {
            d.insert_temp(mention_selected_id(), (prefix.clone(), selected));
        });
        let mut picked: Option<crate::state::MemberRow> =
            if enter { Some(matches[selected].clone()) } else { None };
        // Same stale-width seed as the composer float and the
        // quick-reply popup: the popup's width is dictated
        // from the panel rect.
        super::seed_area_width(
            ui.ctx(),
            egui::Id::unique("mention_popup"),
            egui::Order::Foreground,
            (full_rect.width() - fmargin * 2.0 - 90.0).max(200.0) + 24.0,
        );
        egui::Area::new(egui::Id::unique("mention_popup"))
            .fixed_pos(egui::Pos2::new(
                full_rect.left() + fmargin,
                full_rect.bottom() - COMPOSER_LIFT - self.conversation.composer.stack_h - 8.0,
            ))
            .pivot(egui::Align2::LEFT_BOTTOM)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                crate::theme::popup_frame(t).show(ui, |ui| {
                    ui.set_width((full_rect.width() - fmargin * 2.0 - 90.0).max(200.0));
                    for (idx, row) in matches.iter().enumerate() {
                        if mention_row(ui, t, row, photos[idx], idx == selected) {
                            picked = Some(row.clone());
                        }
                    }
                });
            });
        if let Some(row) = picked {
            // Replace only the fragment: the text before the
            // `@` and after the caret stays, the participant's
            // span lands where the fragment was with a space
            // behind it, and the draft stays unsent for
            // editing. The pick is recorded (one entry per
            // participant) for the send path's mention set.
            let span = crate::live::mention_span_for(&row.address);
            let caret_byte = prefix.len();
            let before = self.conversation.composer.draft[..at].to_owned();
            let after = self.conversation.composer.draft[caret_byte..].to_owned();
            let inserted = format!("{span} ");
            let new_caret = before.chars().count() + inserted.chars().count();
            self.conversation.composer.draft = format!("{before}{inserted}{after}");
            self.conversation.composer.mentions.retain(|p| p.jid != row.address);
            self.conversation.composer.mentions.push(crate::state::MentionPick {
                jid: row.address.clone(),
                span,
            });
            ui.ctx().data_mut(|d| d.insert_temp(qr_pending_cursor_id(), new_caret));
            let _ = self.persist_settings();
        }
    }

    /// Clears the composer's draft and the mention picks that
    /// belong to it: the picks are spans of the draft, so every
    /// path that clears the text (a send, a cancelled edit)
    /// clears them with it instead of leaking one chat's picks
    /// into the next send.
    pub(crate) fn clear_composer_draft(&mut self) {
        self.conversation.composer.draft.clear();
        self.conversation.composer.mentions.clear();
    }

    /// The composer send's live path: the mention set the
    /// draft's picks still stand for (see
    /// `crate::live::mention_send_set`) rides the send, so only
    /// spans the user actually picked, and did not edit away,
    /// attach as mentions.
    pub(crate) fn send_live_text_from_composer(
        &mut self,
        body: &str,
        quoted: Option<backend::QuotedRef>,
    ) {
        let mentions =
            crate::live::mention_send_set(body, &self.conversation.composer.mentions);
        self.send_live_text(body, quoted, &mentions);
    }
}
