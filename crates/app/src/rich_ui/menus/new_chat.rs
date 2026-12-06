//! The new-chat panel's split-out pieces: the picker
//! step's username lookup block, the panel's outcome
//! handling, and the picker's section and seed helpers.

use super::*;

/// The picker's username lookup block: a search typed as
/// a username offers the lookup in place, and the
/// checking, not-found, failed, and key-required states
/// paint under the search pill.
pub(super) fn username_lookup_block(
    ui: &mut egui::Ui,
    t: core::theme::Tokens,
    new_chat: &mut crate::state::NewChatState,
    lookup_username: &mut bool,
    retry_username_key: &mut bool,
) {
    // A search typed as a username offers the username
    // lookup in place: the row names the handle as typed
    // and starts the resolution that opens the chat.
    let typed_username = new_chat.search.trim().to_owned();
    if typed_username.starts_with('@')
        && typed_username.len() > 1
        && new_chat.username_checking.is_none()
        && new_chat.username_key_required.is_none()
        && new_chat_action_row(
            ui,
            t,
            crate::icons::Icon::Plus,
            crate::icons::SIZE_MENU,
            &crate::i18n::tf("chats.message_username", "username", &typed_username),
        )
    {
        *lookup_username = true;
    }
    if new_chat.username_checking.is_some() {
        ui.add_space(SP_1);
        crate::widgets::loading_row(
            ui,
            &crate::i18n::t("chats.checking_username"),
            14.0,
            t.text_secondary,
        );
    }
    if let Some(username) = &new_chat.username_not_found {
        ui.add_space(SP_1);
        ui.label(
            RichText::new(crate::i18n::tf("chats.username_not_found", "username", username))
                .size(12.0)
                .color(rgb(t.text_secondary)),
        );
    }
    if let Some(error) = &new_chat.username_error {
        ui.add_space(SP_1);
        ui.label(RichText::new(error.clone()).size(12.0).color(rgb(t.danger)));
    }
    if let Some(username) = &new_chat.username_key_required {
        let username = username.clone();
        ui.add_space(SP_1);
        ui.label(
            RichText::new(crate::i18n::tf("chats.username_key_required", "username", &username))
                .size(12.0)
                .color(rgb(t.text_secondary)),
        );
        ui.add_space(SP_1);
        ui.horizontal(|ui| {
            crate::widgets::text_field(
                ui,
                t,
                &mut new_chat.username_key,
                &crate::i18n::t("chats.username_key_hint"),
                ui.available_width() - 90.0,
            );
            if crate::widgets::button(
                ui,
                t,
                &crate::i18n::t("chats.username_key_try"),
                crate::widgets::Btn::Secondary,
            )
            .clicked()
            {
                *retry_username_key = true;
            }
        });
    }
}

/// Applies the new-chat panel's gathered outcomes in the
/// panel's own order: the username lookups, the contact
/// form's save, the dialpad's confirm, then back and close.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_new_chat_outcomes(
    app: &mut App,
    lookup_username: bool,
    retry_username_key: bool,
    save: bool,
    dial_start: bool,
    back: bool,
    close: bool,
) {
    if lookup_username {
        let username = app.panels.new_chat.search.clone();
        app.start_username_lookup(username, false);
    }
    if retry_username_key {
        if let Some(username) = app.panels.new_chat.username_key_required.clone() {
            app.start_username_lookup(username, true);
        }
    }
    if save {
        app.do_new_contact_save();
    }
    if dial_start {
        // The dialpad's confirm: the same start-by-number
        // lookup the contact form's Message action runs.
        app.do_new_contact_message();
    }
    if back {
        // Back abandons what the sub-step started: an
        // in-flight check or save loses its claim, so a
        // late outcome cannot open a chat or move the
        // picker after the user left the step.
        app.panels.new_chat.step = crate::state::NewChatStep::Picker;
        app.panels.new_chat.checking = None;
        app.panels.new_chat.saving = None;
        app.panels.new_chat.not_found = None;
        app.panels.new_chat.error = None;
        app.panels.new_chat.save_error = None;
    }
    if close {
        app.close_new_chat();
    }
}

/// One labeled field of the new-contact form, the native
/// construction: a small label over a frameless input on a
/// baseline rule; the label and the rule take the accent
/// while the input has keyboard focus, and the rule rests
/// faint at one point. The label's slot is reserved before
/// the input draws, so its color can answer the input's
/// focus in the same frame. Returns the input's response
/// (its `changed` reports the user's typing).
pub(super) fn labeled_field(
    ui: &mut egui::Ui,
    t: core::theme::Tokens,
    label: &str,
    value: &mut String,
    width: f32,
) -> egui::Response {
    let (label_rect, _) = ui.allocate_exact_size(Vec2::new(width, 15.0), egui::Sense::hover());
    let frame = egui::Frame::new().inner_margin(egui::Margin::symmetric(2, 6));
    let shown = frame.show(ui, |ui| {
        ui.add(
            egui::TextEdit::singleline(value)
                .frame(egui::Frame::NONE)
                .desired_width((width - 4.0).max(0.0)),
        )
    });
    let resp = shown.inner;
    let focused = resp.has_focus();
    ui.painter().text(
        egui::pos2(label_rect.left() + 2.0, label_rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(12.0),
        rgb(if focused { t.accent } else { t.text_secondary }),
    );
    let rect = shown.response.rect;
    let y = rect.bottom() + 1.0;
    let (color, weight) = if focused { (rgb(t.accent), 2.0) } else { (rgb(t.text_faint), 1.0) };
    ui.painter().hline(rect.x_range(), y, egui::Stroke::new(weight, color));
    resp
}

/// The country list step of the new-contact form: a search
/// field and one row per country (flag, name, dial code),
/// the panel's own list grammar. A click records the pick
/// on the state (and marks the form edited) and reports
/// through `picked`; the caller returns to the form.
pub(super) fn country_picker_body(
    ui: &mut egui::Ui,
    t: core::theme::Tokens,
    new_chat: &mut crate::state::NewChatState,
    picked: &mut bool,
) {
    crate::widgets::search_pill(
        ui,
        t,
        egui::Id::unique("new_contact_country_search"),
        &crate::i18n::t("connect.search_country"),
        &mut new_chat.country_search,
    );
    ui.add_space(SP_2);
    egui::ScrollArea::vertical().id_salt("new_contact_countries").show(ui, |ui| {
        for country in crate::countries::COUNTRIES {
            if !crate::countries::matches(country, &new_chat.country_search) {
                continue;
            }
            let row = crate::widgets::list_row_std(
                ui,
                t,
                ("new_contact_country", country.iso.to_owned()),
                country.iso == new_chat.form_country_iso,
                egui::Sense::click(),
            );
            ui.painter().text(
                row.avatar_center(),
                egui::Align2::CENTER_CENTER,
                crate::countries::flag_emoji(country.iso),
                egui::FontId::proportional(22.0),
                rgb(t.text_primary),
            );
            crate::widgets::paint_row_title(
                ui,
                &row,
                country.name,
                crate::theme::medium(15.0),
                rgb(t.text_primary),
                row.rect.width() - 86.0,
            );
            ui.painter().text(
                egui::pos2(row.rect.right() - 16.0, row.rect.center().y),
                egui::Align2::RIGHT_CENTER,
                format!("+{}", country.dial),
                egui::FontId::proportional(14.0),
                rgb(t.text_secondary),
            );
            if row.response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                new_chat.form_country_iso = country.iso.to_owned();
                new_chat.form_dirty = true;
                *picked = true;
            }
        }
    });
}

/// The alphabetical section key for one picker contact:
/// '#' for a name starting with a digit or symbol (a
/// raw-number contact included), else the uppercased first
/// letter.
pub(crate) fn new_chat_section_key(name: &str) -> char {
    match name.chars().next() {
        Some(c) if c.is_alphabetic() => c.to_uppercase().next().unwrap_or('#'),
        _ => '#',
    }
}

/// The avatar color seed for a picker row: a stable hash of
/// the person's name and number, so a contact wears the
/// same disc color in every frame and session.
pub(crate) fn new_chat_seed(name: &str, phone: &str) -> u8 {
    let mut hash: u32 = 0;
    for byte in name.bytes().chain(phone.bytes()) {
        hash = hash.wrapping_mul(31).wrapping_add(u32::from(byte));
    }
    (hash % 251) as u8
}
