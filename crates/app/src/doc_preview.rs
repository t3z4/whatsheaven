//! The document preview screen: WhatsApp's full-screen
//! answer to a document pick, drawn over the conversation
//! panel. The picked file stands in the middle of the chat
//! backdrop (a document as its card, a photo or video as its
//! image), the staged set rides as a thumbnail strip when it
//! holds more than one file, and the caption pill and the
//! round accent send button close the bottom. Closing the
//! screen (the X, or Escape) unstages everything; sending
//! goes through the same `send_staged` the composer strip
//! sends through, with the caption riding the first file.

use super::*;
use crate::theme::rgb;
use core::theme::Tokens;
use eframe::egui::{Align, CornerRadius, Layout, Pos2, Sense, Stroke, Vec2};
use state::{StagedKind, StagedMedia};

/// The index of the first document a `stage_files` call
/// added at or after `base` (the stage length when the call
/// began), or `None` when the call staged no document: the
/// document preview screen opens on exactly this index.
pub(crate) fn first_staged_document(staged: &[StagedMedia], base: usize) -> Option<usize> {
    staged
        .iter()
        .enumerate()
        .skip(base)
        .find(|(_, item)| item.kind == StagedKind::Document)
        .map(|(index, _)| index)
}

/// A byte count the way the document preview's meta line
/// states it, mirroring the document bubble's own format:
/// bytes under 1 KiB, whole KiB below 1 MiB, then MiB with
/// one decimal.
fn doc_size_label(size_bytes: u64) -> String {
    if size_bytes < 1024 {
        format!("{size_bytes} B")
    } else if size_bytes < 1024 * 1024 {
        format!("{} KB", size_bytes / 1024)
    } else {
        format!("{:.1} MB", size_bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Trims `text` with a trailing ellipsis until its laid-out
/// width fits `max_w`: the preview's file name states the
/// whole name when it fits and never paints past its stage.
fn fit_text(painter: &egui::Painter, text: &str, font: egui::FontId, max_w: f32) -> String {
    let fits = |s: &str| {
        painter.layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::WHITE).size().x <= max_w
    };
    if fits(text) {
        return text.to_owned();
    }
    let mut out = text.to_owned();
    while !out.is_empty() && !fits(&format!("{out}…")) {
        out.pop();
    }
    format!("{out}…")
}

impl App {
    /// Drops the whole stage without sending: the preview
    /// screen's close (its X, or Escape). Pasted temp files
    /// backing the stage are deleted with it, the caption
    /// goes too, and the preview closes.
    pub(crate) fn discard_staged(&mut self) {
        let dropped = std::mem::take(&mut self.conversation.composer.staged);
        for item in &dropped {
            crate::attach::discard_pasted_temp(&item.path);
        }
        self.conversation.composer.staged_caption.clear();
        self.conversation.composer.staged_chat = None;
        self.conversation.composer.doc_preview = None;
    }

    /// Draws the preview screen over the conversation panel
    /// while it is open (see the module docs). `engaged` is
    /// the conversation draw's read-by-action flag, forwarded
    /// to the send.
    pub(crate) fn draw_doc_preview(
        &mut self,
        ui: &mut egui::Ui,
        panel: egui::Rect,
        engaged: &mut bool,
    ) {
        let Some(index) = self.conversation.composer.doc_preview else {
            return;
        };
        if self.conversation.composer.staged.is_empty() {
            self.conversation.composer.doc_preview = None;
            return;
        }
        let t = self.tokens();
        let ctx = ui.ctx().clone();
        let index = index.min(self.conversation.composer.staged.len() - 1);
        self.conversation.composer.doc_preview = Some(index);

        // Backdrop: the chat backdrop token, opaque, and the
        // first interact swallows every click that lands on
        // it, so nothing under the screen can be reached.
        ui.painter().rect_filled(panel, CornerRadius::ZERO, rgb(t.bg_chat));
        let _ = ui.interact(panel, egui::Id::new("doc_preview_scrim"), Sense::click());

        let mut close = self.draw_doc_close(ui, panel, t);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        self.draw_doc_stage(ui, panel, t);
        let add_more = self.draw_doc_strip(ui, panel, t);
        let send = self.draw_doc_caption_row(ui, panel, t);

        let focus_key = egui::Id::new("doc_preview_caption_focused");
        if add_more {
            self.pick_document(&ctx);
        }
        if close {
            self.discard_staged();
            ctx.data_mut(|d| d.insert_temp(focus_key, false));
        } else if send {
            self.send_staged(engaged);
            ctx.data_mut(|d| d.insert_temp(focus_key, false));
        }
    }

    /// The close control at the screen's top left, its only
    /// chrome: true when clicked.
    fn draw_doc_close(&mut self, ui: &mut egui::Ui, panel: egui::Rect, t: Tokens) -> bool {
        let rect = egui::Rect::from_min_size(panel.min + Vec2::new(12.0, 12.0), Vec2::splat(40.0));
        let resp = ui
            .interact(rect, egui::Id::new("doc_preview_close"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.hovered() {
            ui.painter().circle_filled(rect.center(), 20.0, rgb(t.bg_panel_alt));
        }
        crate::icons::draw(
            ui.painter(),
            crate::icons::Icon::X,
            rect.center(),
            22.0,
            rgb(t.text_primary),
            rgb(t.bg_chat),
        );
        resp.clicked()
    }

    /// The stage: the selected file, centered between the
    /// close row and the strip and caption rows. A file with
    /// a decoded thumbnail shows the image itself; anything
    /// else (a document, or media whose thumbnail never
    /// decoded) shows the document card: glyph and extension
    /// on a panel card, the name under it, and the size read
    /// from disk under the name.
    fn draw_doc_stage(&mut self, ui: &mut egui::Ui, panel: egui::Rect, t: Tokens) {
        let index = self.conversation.composer.doc_preview.unwrap_or(0);
        let (kind, name, path, thumb) = {
            let staged_item = &self.conversation.composer.staged[index];
            (
                staged_item.kind,
                staged_item.name.clone(),
                staged_item.path.clone(),
                staged_item.thumb.as_ref().map(|tex| (tex.id(), tex.size_vec2())),
            )
        };
        let stage = egui::Rect::from_min_max(
            egui::pos2(panel.left(), panel.top() + 64.0),
            egui::pos2(panel.right(), panel.bottom() - 168.0),
        );
        if kind != StagedKind::Document && thumb.is_some() {
            let (tex_id, tex_size) = thumb.unwrap();
            let scale = (420.0 / tex_size.x).min(300.0 / tex_size.y).min(1.5);
            let rect = egui::Rect::from_center_size(stage.center(), tex_size * scale);
            ui.painter().image(
                tex_id,
                rect,
                egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                egui::Color32::WHITE,
            );
            return;
        }
        let card = egui::Rect::from_center_size(stage.center(), Vec2::new(232.0, 248.0));
        ui.painter().rect_filled(card, CornerRadius::same(12), rgb(t.bg_panel_alt));
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e)
            .filter(|e| !e.is_empty() && e.len() <= 5)
            .map(str::to_uppercase);
        crate::icons::draw(
            ui.painter(),
            crate::icons::Icon::Document,
            egui::pos2(card.center().x, card.top() + 92.0),
            84.0,
            rgb(t.text_secondary),
            rgb(t.bg_panel_alt),
        );
        if let Some(ext) = ext {
            ui.painter().text(
                egui::pos2(card.center().x, card.top() + 168.0),
                egui::Align2::CENTER_CENTER,
                ext,
                crate::theme::semibold(14.0),
                rgb(t.text_secondary),
            );
        }
        let name_w = (stage.width() - 96.0).min(460.0);
        let name = fit_text(ui.painter(), &name, crate::theme::medium(15.0), name_w);
        ui.painter().text(
            egui::pos2(stage.center().x, card.bottom() + 22.0),
            egui::Align2::CENTER_CENTER,
            name,
            crate::theme::medium(15.0),
            rgb(t.text_primary),
        );
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        ui.painter().text(
            egui::pos2(stage.center().x, card.bottom() + 44.0),
            egui::Align2::CENTER_CENTER,
            doc_size_label(size),
            egui::FontId::proportional(13.0),
            rgb(t.text_secondary),
        );
    }

    /// The thumbnail strip, drawn when the staged set holds
    /// more than one file: one tile per file, the selected
    /// tile ringed in the accent, a remove badge per tile
    /// (removing the last file closes the screen), and an add
    /// tile at the end. True when the add tile was clicked.
    fn draw_doc_strip(&mut self, ui: &mut egui::Ui, panel: egui::Rect, t: Tokens) -> bool {
        let len = self.conversation.composer.staged.len();
        if len <= 1 {
            return false;
        }
        let selected = self.conversation.composer.doc_preview.unwrap_or(0);
        let tile = 54.0;
        let gap = 8.0;
        let total = (len as f32 + 1.0) * tile + (len as f32) * gap;
        let mut x = panel.center().x - total / 2.0;
        let y = panel.bottom() - 148.0;
        let mut select: Option<usize> = None;
        let mut remove: Option<usize> = None;
        let mut add_more = false;
        for i in 0..len {
            let rect = egui::Rect::from_min_size(egui::pos2(x, y), Vec2::splat(tile));
            let resp = ui
                .interact(rect, egui::Id::new(("doc_preview_tile", i)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let staged_item = &self.conversation.composer.staged[i];
            if let Some(tex) = &staged_item.thumb {
                ui.painter().image(
                    tex.id(),
                    rect,
                    egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            } else {
                ui.painter().rect_filled(rect, CornerRadius::same(6), rgb(t.bg_panel_alt));
                crate::icons::draw(
                    ui.painter(),
                    crate::icons::Icon::Document,
                    rect.center(),
                    22.0,
                    rgb(t.text_secondary),
                    rgb(t.bg_panel_alt),
                );
            }
            if i == selected {
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(6),
                    Stroke::new(2.0, rgb(t.accent)),
                    egui::StrokeKind::Outside,
                );
            }
            if resp.clicked() {
                select = Some(i);
            }
            let badge_c = egui::pos2(rect.right() - 2.0, rect.top() + 2.0);
            let badge = ui
                .interact(
                    egui::Rect::from_center_size(badge_c, Vec2::splat(16.0)),
                    egui::Id::new(("doc_preview_remove", i)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().circle_filled(badge_c, 8.0, rgb(t.bg_panel));
            crate::icons::draw(
                ui.painter(),
                crate::icons::Icon::X,
                badge_c,
                10.0,
                rgb(t.text_primary),
                rgb(t.bg_panel),
            );
            if badge.clicked() {
                remove = Some(i);
            }
            x += tile + gap;
        }
        let add_rect = egui::Rect::from_min_size(egui::pos2(x, y), Vec2::splat(tile));
        let add_resp = ui
            .interact(add_rect, egui::Id::new("doc_preview_add"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(
            add_rect,
            CornerRadius::same(6),
            Stroke::new(1.0, rgb(t.border)),
            egui::StrokeKind::Inside,
        );
        crate::icons::draw(
            ui.painter(),
            crate::icons::Icon::Plus,
            add_rect.center(),
            22.0,
            rgb(t.text_secondary),
            rgb(t.bg_chat),
        );
        if add_resp.clicked() {
            add_more = true;
        }
        if let Some(i) = select {
            self.conversation.composer.doc_preview = Some(i);
        }
        if let Some(i) = remove {
            let removed = self.conversation.composer.staged.remove(i);
            crate::attach::discard_pasted_temp(&removed.path);
            if self.conversation.composer.staged.is_empty() {
                self.conversation.composer.staged_caption.clear();
                self.conversation.composer.staged_chat = None;
                self.conversation.composer.doc_preview = None;
            } else if selected >= self.conversation.composer.staged.len() {
                self.conversation.composer.doc_preview =
                    Some(self.conversation.composer.staged.len() - 1);
            }
        }
        add_more
    }

    /// The caption pill and the send disc, one row at the
    /// screen's bottom. The pill edits the stage's existing
    /// caption state, so what is typed here is exactly what
    /// the send carries; the disc is badged with the file
    /// count when more than one file is staged. True when
    /// the message should send (disc clicked, or Enter in
    /// the caption).
    fn draw_doc_caption_row(&mut self, ui: &mut egui::Ui, panel: egui::Rect, t: Tokens) -> bool {
        let ctx = ui.ctx().clone();
        let len = self.conversation.composer.staged.len();
        let row_w = (panel.width() - 48.0).min(680.0);
        let row_x = panel.center().x - row_w / 2.0;
        let pill = egui::Rect::from_min_size(
            egui::pos2(row_x, panel.bottom() - 76.0),
            Vec2::new(row_w - 60.0, 48.0),
        );
        ui.painter().rect_filled(pill, CornerRadius::same(24), rgb(t.bg_panel_alt));
        let inner = pill.shrink2(Vec2::new(16.0, 6.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)),
        );
        let edit = child.add(
            egui::TextEdit::singleline(&mut self.conversation.composer.staged_caption)
                .id(egui::Id::new("doc_preview_caption"))
                .frame(egui::Frame::NONE)
                .hint_text(crate::i18n::t("attach.caption_hint"))
                .desired_width(inner.width()),
        );
        let focus_key = egui::Id::new("doc_preview_caption_focused");
        let focused_once = ctx.data(|d| d.get_temp::<bool>(focus_key).unwrap_or(false));
        if !focused_once {
            edit.request_focus();
            ctx.data_mut(|d| d.insert_temp(focus_key, true));
        }
        let mut send = edit.has_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));

        let disc_c = egui::pos2(row_x + row_w - 24.0, panel.bottom() - 52.0);
        let disc = egui::Rect::from_center_size(disc_c, Vec2::splat(48.0));
        let send_resp = ui
            .interact(disc, egui::Id::new("doc_preview_send"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().circle_filled(disc_c, 24.0, rgb(t.accent));
        crate::icons::draw(
            ui.painter(),
            crate::icons::Icon::Send,
            disc_c,
            22.0,
            egui::Color32::WHITE,
            rgb(t.accent),
        );
        if len > 1 {
            let badge_c = egui::pos2(disc_c.x + 17.0, disc_c.y - 17.0);
            ui.painter().circle_filled(badge_c, 9.0, rgb(t.accent));
            ui.painter().circle_stroke(badge_c, 9.0, Stroke::new(2.0, rgb(t.bg_chat)));
            ui.painter().text(
                badge_c,
                egui::Align2::CENTER_CENTER,
                len.to_string(),
                crate::theme::semibold(10.0),
                egui::Color32::WHITE,
            );
        }
        if send_resp.clicked() {
            send = true;
        }
        send
    }
}

#[cfg(test)]
mod tests {
    use super::{doc_size_label, first_staged_document};
    use crate::state::{StagedKind, StagedMedia};

    fn staged_item(kind: StagedKind, name: &str) -> StagedMedia {
        StagedMedia {
            kind,
            name: name.to_owned(),
            path: std::path::PathBuf::from(name),
            mime: String::new(),
            view_once: false,
            thumb: None,
        }
    }

    /// The preview opens on the first document a staging
    /// call added: documents already staged before the call
    /// do not count, and a photos-only call opens nothing.
    #[test]
    fn first_staged_document_finds_only_new_documents() {
        let staged = vec![
            staged_item(StagedKind::Document, "old.pdf"),
            staged_item(StagedKind::Photo, "a.png"),
            staged_item(StagedKind::Document, "new.pdf"),
        ];
        assert_eq!(first_staged_document(&staged, 1), Some(2));
        assert_eq!(first_staged_document(&staged, 0), Some(0));
        let photos = vec![staged_item(StagedKind::Photo, "a.png")];
        assert_eq!(first_staged_document(&photos, 0), None);
        assert_eq!(first_staged_document(&staged, 3), None);
    }

    /// The preview's size label follows the document
    /// bubble's format: bytes, whole KiB, then one-decimal
    /// MiB.
    #[test]
    fn doc_size_label_states_bytes_kib_and_mib() {
        assert_eq!(doc_size_label(0), "0 B");
        assert_eq!(doc_size_label(512), "512 B");
        assert_eq!(doc_size_label(24 * 1024), "24 KB");
        assert_eq!(doc_size_label(3 * 1024 * 1024 / 2), "1.5 MB");
    }
}
