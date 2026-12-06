//! App construction: building the root state from arguments and stored settings.

use super::*;

impl App {
    pub(crate) fn new(args: Args, egui_ctx: &egui::Context) -> Self {
        // In live mode the demo dataset is discarded the moment
        // start_live runs, so building it was pure startup waste.
        let (chats, conversation) = if args.live {
            (Vec::new(), Vec::new())
        } else {
            let mut chats = core::model::demo_chats();
            // Every demo chat carries its own consistent conversation
            // (see core::model::demo_messages_for and its invariants).
            for chat in &mut chats {
                chat.messages = core::model::demo_messages_for(chat.id);
                chat.sync_preview_from_last();
            }
            // Demo presentation seeds: a few archived chats (so the
            // Archived screen and its rail badge have real content) and a few starred messages (so the Starred screen is not
            // empty). Chat 4 keeps unread 2 and chat 12 unread 1, so the archived unread badge counts 2; chat 11 has none.
            // Channels stay unarchived so that screen stays populated.
            for chat in &mut chats {
                if matches!(chat.id, 4 | 11 | 12) {
                    chat.archived = true;
                }
                for msg in &mut chat.messages {
                    if matches!(msg.id, 102 | 2003 | 3003) {
                        msg.starred = true;
                    }
                }
            }
            // The open conversation is chat 1's messages after
            // seeding, so its starred copy matches the store.
            let conversation = chats
                .iter()
                .find(|c| c.id == 1)
                .map(|c| c.messages.clone())
                .unwrap_or_else(core::model::demo_conversation);
            (chats, conversation)
        };
        // The initially open chat (id 1) gets its unread divider snapshot, like any chat opened later.
        let initial_divider = unread_divider_for(
            chats.iter().find(|c| c.id == 1).map_or(0, |c| c.unread),
            &conversation,
        );
        let mut app = Self {
            settings: SettingsState {
                settings_search: args.settings_search.clone().unwrap_or_default(),
                settings_highlight: None,
                zoom_percent: 100,
                enter_sends: true,
                spell_check: true,
                spell_personal: Vec::new(),
                spell_personal_text: String::new(),
                spell_dict_expanded: false,
                spell_checker: None,
                spell_names_chat: None,
                replace_emoticons: true,
                animated_autoplay: true,
                settings_tab: match std::env::args()
                    .collect::<Vec<_>>()
                    .windows(2)
                    .find(|w| w[0] == "--tab")
                    .map(|w| w[1].as_str())
                {
                    Some("chats") => "Chats",
                    Some("notifications") => "Notifications",
                    Some("privacy") => "Privacy & Security",
                    Some("shortcuts") => "Shortcuts",
                    Some("account") => "Account",
                    Some("help") => "Help",
                    Some("about") => "About",
                    _ => "Appearance",
                },
                notify_messages: true,
                notify_groups: true,
                notify_sound: true,
                notify_preview: false,
                read_receipts: true,
                default_ephemeral_secs: 0,
                chat_doodle: true,
                saturation: args.saturation,
                contrast: args.contrast,
                treatment_override: args.treatment_override,
                link_previews: true,
                link_previews_synced: None,
                motion: crate::motion::MotionSetting::Full,
                notify_snapshot: None,
            },
            shell: ShellState {
                screen: args.screen,
                theme_choice: args.theme,
                theme_fade_from: None,
                theme_fade_target: None,
                theme_fade_start: None,
                tokens: resolve_tokens(
                    args.theme.resolve(true) == ThemeId::Dark,
                    args.saturation,
                    args.contrast,
                    args.treatment_override,
                ),
                single_pane: false,
                portrait: false,
                conversation_open: false,
                settings_page_open: false,
                settings_dest_open: std::env::args().any(|a| a == "--tab")
                    || args.settings_search.is_some(),
                settings_painted_frame: None,
                shortcuts_open: false,
                shortcuts_page_seen: false,
                theme_dialog_open: false,
                theme_dialog_pick: args.theme,
                account_menu_open: args.account_menu,
                account_menu_open_frame: None,
                profile_anchor: None,
                notice: if args.error_notice {
                    Some(Notice::error_detailed(
                        "Export failed: the export worker stopped.",
                        "channel closed before the export finished",
                        "chat export",
                    ))
                } else {
                    None
                },
                error_copied_at: None,
                crash_report: core::crash::unseen_report(&backend::data_dir().join("crashes")),
                crash_details_open: false,
                crash_copied: false,
                ui_confirm: None,
                clear_keep_starred: false,
                anim: AnimState {
                    picker: None,
                    chat_fade: None,
                    send_pulse: None,
                    picker_was_open: false,
                    picker_tab_was: String::new(),
                    picker_closing: false,
                    chat_fade_pending: false,
                    started: 0,
                    viewer_reveal: None,
                    screen_fade: None,
                    screen_key: None,
                    settings_fade: None,
                    settings_key: None,
                    panel_slide: None,
                    panel_key: None,
                    panel_dir: 1.0,
                    subpanel_slide: None,
                    subpanel_key: None,
                    subpanel_dir: 1.0,
                },
                disappearing_open: false,
                debug: DebugState {
                    mode: args.debug,
                    trace: core::debug::TraceRing::default(),
                    flow_start: std::time::Instant::now(),
                    export_open: false,
                    include_bodies: false,
                    reveal_bodies: false,
                },
            },
            chatlist: ChatListState {
                preview_sources: std::collections::HashMap::new(),
                fallback_chat: core::model::Chat {
                    id: 0,
                    kind: core::model::ChatKind::Dm,
                    title: "No chats yet".to_owned(),
                    subtitle: String::new(),
                    preview: String::new(),
                    preview_sender: None,
                    preview_mine: false,
                    preview_delivery: None,
                    preview_media: None,
                    time: String::new(),
                    unread: 0,
                    mentions: 0,
                    pinned: false,
                    muted: false,
                    mute_until: 0,
                    favorite: false,
                    avatar_seed: 0,
                    verified: false,
                    meta_ai: false,
                    community: None,
                    archived: false,
                    locked: false,
                    ephemeral_secs: 0,
                    messages: Vec::new(),
                },
                chats,
                selected_chat: 1,
                pending_select_chat: None,
                pending_community: None,
                filter: args.screen.filter(),
                search: String::new(),
                qa_scroll_top: args.scroll_top,
                qa_scroll_to: args.scroll_to,
                keep_archived: true,
                filter_memo: std::cell::RefCell::new(None),
                header_menu_open: args.header_menu,
                labels_menu_open: args.labels_menu,
            },
            conversation: ConversationState {
                conversation,
                composer: ComposerState {
                    draft: if args.demo_draft {
                        "Sure, I will send the file tomorrow".to_owned()
                    } else {
                        String::new()
                    },
                    chat_drafts: std::collections::HashMap::new(),
                    chat_parked: std::collections::HashMap::new(),
                    staged_chat: None,
                    stack_h: 84.0,
                    rich_menu_open: false,
                    poll_draft: None,
                    event_draft: None,
                    staged: Vec::new(),
                    staged_caption: String::new(),
                    location_draft: None,
                    reply_to: None,
                    comment_to: None,
                    editing_id: None,
                    mentions: Vec::new(),
                },
                unread_divider: initial_divider,
                scroll_bottom_requested: false,
                sent_counter: 0,
                last_expiry_scan: 0,
                last_expiry_reconcile: 0,
                expiry_anchor: None,
                reaction_actors: std::collections::HashMap::new(),
                my_reactions: std::collections::HashMap::new(),
                pending_reactions: std::collections::HashMap::new(),
                pending_channel_reactions: std::collections::HashMap::new(),
                pending_stars: std::collections::HashMap::new(),
                pending_pins: std::collections::HashMap::new(),
                pending_keeps: std::collections::HashMap::new(),
                pending_poll_votes: std::collections::HashMap::new(),
                pending_event_rsvps: std::collections::HashMap::new(),
                pending_event_edits: std::collections::HashMap::new(),
                event_edit_draft: None,
                event_guests: std::collections::HashMap::new(),
                pending_chat_actions: std::collections::HashMap::new(),
                pending_lock_actions: std::collections::HashMap::new(),
                pending_favorites: std::collections::HashMap::new(),
                pending_unread: std::collections::HashMap::new(),
                pending_blocks: std::collections::HashMap::new(),
                pending_contact_remove: None,
                contact_remove_seq: 0,
                pending_group_info: std::collections::HashMap::new(),
                pending_leave: std::collections::HashMap::new(),
                pending_timers: std::collections::HashMap::new(),
                pending_edits: std::collections::HashMap::new(),
                pending_revokes: std::collections::HashMap::new(),
                pending_delete_for_me: std::collections::HashMap::new(),
                pending_clears: std::collections::HashMap::new(),
                pending_chat_deletes: std::collections::HashSet::new(),
                picker: PickerState {
                    open: args.picker.is_some(),
                    tab: args.picker.clone().unwrap_or_else(|| "emoji".to_owned()),
                    emoji_search: String::new(),
                    emoji_recents: crate::rich_ui::emoji::load_recents(),
                    sticker_packs: Vec::new(),
                    sticker_new_pack: String::new(),
                    sticker_new_text: String::new(),
                    sticker_textures: crate::extras::TextureCache::new(
                        crate::extras::MAX_STICKER_TEXTURES,
                    ),
                    sticker_failures: crate::extras::StickerFailureCache::default(),
                    sticker_pending: std::collections::HashSet::new(),
                    sticker_tx: None,
                    sticker_rx: None,
                    synced_sticker_refs: None,
                    synced_sticker_bytes: std::collections::HashMap::new(),
                    synced_sticker_textures: crate::extras::TextureCache::new(
                        crate::extras::MAX_STICKER_TEXTURES,
                    ),
                    synced_sticker_fetching: std::collections::HashSet::new(),
                    synced_sticker_failed: std::collections::HashSet::new(),
                },
                message_info_id: None,
                reaction_picker_id: None,
                scroll_to_message: None,
                stream_heights: std::collections::HashMap::new(),
                stream_anchor: None,
                stream_anchor_offset: 0.0,
                stream_anchor_chat: 0,
                stream_last_offset: 0.0,
                stream_last_viewport: 0.0,
                stream_was_bottom: true,
                highlight_message: None,
                highlight_started: None,
                chat_search: ChatSearch::default(),
                photo_editor: None,
                detached_chat: None,
                staged_send: None,
                bubble_menu: None,
                menu_choice: None,
                text_selection: None,
                selection_chat: None,
                selection_drag: false,
                forward_from: None,
                forward_source_chat: None,
                typing_sent_for: None,
                recording_sent_for: None,
            },
            panels: PanelState {
                starred_search: String::new(),
                updates: UpdatesState {
                    feed: Vec::new(),
                    mine: Vec::new(),
                    viewed: std::collections::HashSet::new(),
                    status_muted: std::collections::HashSet::new(),
                    muted_expanded: false,
                    portrait_search_open: false,
                    portrait_search: String::new(),
                    status_privacy_mode: "contacts".to_owned(),
                    status_privacy_list: Vec::new(),
                    status_privacy_synced: false,
                    viewer: None,
                    composer_open: false,
                    draft: String::new(),
                    staged: None,
                    pending_media: None,
                    error: None,
                    posting: false,
                    last_audience: Vec::new(),
                    post_audiences: std::collections::HashMap::new(),
                    local_seq: 0,
                    reaction_actors: std::collections::HashMap::new(),
                    reaction_pending: std::collections::HashMap::new(),
                    status_viewers: std::collections::HashMap::new(),
                    clock_anchor: None,
                },
                qa_community_scroll: args.community_scroll,
                groups: GroupsState {
                    live_members: std::collections::HashMap::new(),
                    own_admin: std::collections::HashMap::new(),
                    members_requested: std::collections::HashSet::new(),
                    invite_link: None,
                    approval: std::collections::HashMap::new(),
                    modes: std::collections::HashMap::new(),
                    permissions: std::collections::HashMap::new(),
                    join_requests: None,
                    join_link_open: false,
                    join_link_input: String::new(),
                    join_link_error: None,
                    join_preview: None,
                    own_member_labels: std::collections::HashMap::new(),
                    member_search: String::new(),
                    member_search_open: false,
                    members_expanded: false,
                    member_label_open: false,
                    member_label_draft: String::new(),
                    member_label_draft_chat: None,
                    member_label_pending: None,
                    share_history: false,
                    history_retry_chat: None,
                    reported: None,
                    reported_requested: std::collections::HashSet::new(),
                    reported_error: None,
                    create_error: None,
                    create_pending: false,
                    participant_add_awaiting: None,
                    create_name: String::new(),
                    create_participants: Vec::new(),
                    create_search: String::new(),
                },
                new_chat: NewChatState::new(&args),
                business: BusinessState::new(),
                settings_blocked_open: args.blocked_page,
                privacy_subpage: args.privacy_page,
                block_picker_open: false,
                profile_form_for: None,
                contact_picker_open: false,
                add_participant_input: String::new(),
                group_subject_edit: String::new(),
                group_desc_edit: String::new(),
                group_desc_edit_open: false,
                add_member_open: false,
                profile_open: args.profile,
                profile_dock_overlay: false,
                profile_verify: args.verify,
                profile_starred: args.dock_starred,
                profile_chat_lock: args.chat_lock,
                my_profile: crate::profile::MyProfileState::default(),
                my_profile_open: args.own_business_editor,
                joined_community_groups: std::collections::HashSet::new(),
                community_desc_expanded: None,
                communities_expanded: std::collections::HashSet::new(),
                open_community: None,
                community_home_from_overview: false,
                global_search: GlobalSearch::default(),
                gallery_section: None,
                media_hub: MediaHubState::default(),
                community_origin: None,
                channel_find_page_open: false,
                channel_find_query: String::new(),
                channel_find_filter: crate::state::ChannelFindFilter::Explore,
                channel_find_loading: false,
                channel_follow_pending: std::collections::HashSet::new(),
                channel_find_opened_at: None,
                channel_found: None,
                channel_found_query: None,
                channel_lookup_submitted: None,
                channel_panel_notice: None,
                channel_create_open: false,
                channel_create_name: String::new(),
                channel_create_desc: String::new(),
                channel_create_error: None,
                channel_create_error_reportable: false,
                channel_edit_name: String::new(),
                channel_edit_desc: String::new(),
                channel_edit_seeded_for: None,
                channel_edit_seed_name: String::new(),
                channel_edit_seed_desc: String::new(),
                channel_admin_target: String::new(),
                channel_info_for: None,
                channel_poll_for: None,
                channel_poll_question: String::new(),
                channel_poll_options: vec![String::new(), String::new()],
                channel_poll_multiple: false,
                community_create_open: false,
                community_create_name: String::new(),
                community_create_error: None,
                community_link_picker_open: false,
                community_subgroup_name: String::new(),
                starred_memo: std::cell::RefCell::new(None),
            },
            calls: CallState {
                entries: if args.live {
                    Vec::new()
                } else {
                    crate::calls::demo_call_log(now_unix() as i64)
                },
                live_entries: Vec::new(),
                recorded_ids: std::collections::HashSet::new(),
                search: String::new(),
                missed_only: args.calls_missed,
                search_open: false,
                picker_open: args.calls_picker,
                outgoing_video: false,
                outgoing_link: false,
                picker_search: String::new(),
                dial: CallDialState::default(),
                active: None,
                pending_incoming: None,
                link_create_open: false,
                link_create_video: true,
                link_created: None,
                link_join_open: args.calls_join_link || args.calls_join_link_preview,
                link_input: if args.calls_join_link_preview {
                    "https://call.whatsapp.com/video/fake-link-1622".to_owned()
                } else {
                    String::new()
                },
                link_preview: None,
                link_attempt: String::new(),
                link_error: None,
                link_busy: false,
                invite_open: false,
                media: crate::call_ui::CallMediaState::default(),
            },
            session: SessionState {
                pair_mode: if args.pair_code || args.pair_form {
                    PairMode::Code
                } else {
                    PairMode::Qr
                },
                pair_phone: crate::countries::compose_number(
                    crate::countries::default_country().dial,
                    "",
                ),
                pair_country_iso: crate::countries::default_country().iso.to_owned(),
                pair_national: String::new(),
                country_picker_open: args.country_picker,
                country_search: String::new(),
                country_anchor: None,
                connect_card_rect: None,
                pair_code_shown: args.pair_code,
                live_mode: false,
                live: None,
                live_start_error: None,
                logged_out: false,
                stored_session: false,
                restore_gate: None,
                archive_load: None,
                archive_load_gen: 0,
                archive_reopen: None,
                privacy_state: std::collections::BTreeMap::new(),
                own_presence_sent: None,
                contact_about: std::collections::HashMap::new(),
                contact_about_requested: std::collections::HashSet::new(),
                contact_about_bulk_requested: std::collections::HashSet::new(),
                contact_info: std::collections::HashMap::new(),
                contact_info_requested: std::collections::HashSet::new(),
                username_lookup_in_flight: None,
                privacy_exception_lists: std::collections::BTreeMap::new(),
                privacy_exceptions_open: None,
                protocol_ids: std::collections::HashMap::new(),
                sender_jids: std::collections::HashMap::new(),
                interactive_answers: std::collections::HashMap::new(),
                sender_msgs: std::collections::HashMap::new(),
                unread_live: std::collections::HashMap::new(),
                self_read_adopted: std::collections::HashSet::new(),
                receipt_log: std::collections::HashMap::new(),
                receipt_log_order: std::collections::VecDeque::new(),
                live_typing: std::collections::HashMap::new(),
                live_presence: std::collections::HashMap::new(),
                presence_watch: None,
                typing_names: std::collections::HashMap::new(),
                blocked_chats: std::collections::HashSet::new(),
                lock_code: None,
                app_lock_enabled: false,
                app_locked_now: false,
                lock_logout_armed: false,
                folder_unlocked: args.locked_open,
                code_prompt: crate::state::qa_code_prompt(&args),
                code_entry: crate::state::qa_code_entry(&args),
                code_entry_repeat: crate::state::qa_code_repeat(&args),
                code_error: None,
                lock_current_entry: String::new(),
                lock_new_entry: String::new(),
                lock_form_error: None,
                synced_sticker_favorites: std::collections::HashSet::new(),
                synced_recent_sticker_removals: std::collections::HashMap::new(),
                zip_gather: None,
                zip_export_rx: None,
                session_communities: Vec::new(),
                participating_communities: Vec::new(),
                participating_loaded: false,
                qa_empty_communities: args.empty_communities,
                participating_requested: false,
                community_subgroups: std::collections::HashMap::new(),
                community_query_requested: std::collections::HashSet::new(),
                community_other_chats: Vec::new(),
                community_linked_members: std::collections::HashMap::new(),
                chat_parents: std::collections::HashMap::new(),
                session_announcements: Vec::new(),
                pending_notifications: Vec::new(),
                event_queue: std::collections::VecDeque::new(),
                event_batch: crate::live::EventBatch::default(),
                export_rx: None,
            },
            services: Services {
                egui_ctx: Some(egui_ctx.clone()),
                tray_residence: true,
                autostart: false,
                pending_link: args.deep_link.clone(),
                quit_requested: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                tray_hide_notice_shown: false,
                tray_hide_failed_notice_shown: false,
                tray: None,
                tray_last_unread: 0,
                update: UpdateState {
                    phase: crate::update::UpdatePhase::Idle,
                    release: None,
                    rx: None,
                    last_check: 0,
                    auto_check: true,
                    manual: false,
                    startup_done: false,
                    target: None,
                },
            },
            media: MediaState {
                photo_texture: None,
                textures: crate::extras::TextureCache::new(crate::extras::MAX_MEDIA_TEXTURES),
                avatar_textures: crate::extras::TextureCache::new(
                    crate::extras::MAX_AVATAR_TEXTURES,
                ),
                live_avatar_textures: crate::extras::TextureCache::new(
                    crate::extras::MAX_AVATAR_TEXTURES,
                ),
                sticker_fetch: std::collections::HashMap::new(),
                photo_thumb_textures: crate::extras::TextureCache::new(
                    crate::extras::MAX_MEDIA_TEXTURES,
                ),
                opened_view_once: std::collections::HashSet::new(),
                viewing_photo: if args.open_viewonce { Some(112) } else { None },
                photo_fetch: std::collections::HashMap::new(),
                downloads: std::collections::HashSet::new(),
                view_once_shown: None,
                voice_player: None,
                voice_fetch: std::collections::HashMap::new(),
                voice_wanted: None,
                voice_pcm: None,
                voice_pending_seek: std::collections::HashMap::new(),
                voice_sink: crate::player::VoiceSink::Device,
                voice_rates: std::collections::HashMap::new(),
                video_textures: crate::extras::TextureCache::new(crate::extras::MAX_MEDIA_TEXTURES),
                embedded_textures: crate::extras::TextureCache::new(
                    crate::extras::MAX_MEDIA_TEXTURES,
                ),
                thumb_decode_failed: std::collections::HashSet::new(),
                avatar_decode_failed: std::collections::HashSet::new(),
                video_fetch: std::collections::HashMap::new(),
                poster_fetch: std::collections::HashMap::new(),
                video_files: std::collections::HashMap::new(),
                video_bytes: std::collections::HashMap::new(),
                video_player: None,
                video_presented: None,
                video_frame: None,
                video_frame_key: None,
                recorder: None,
            },
        };
        app.load_persisted_state();
        // The persisted load recorded any stored language
        // choice; resolve the UI locale now (stored choice,
        // then the system language), before the first frame
        // looks a string up.
        crate::i18n::activate();
        app.shell.tokens = app.base_tokens();
        crate::update::cleanup_stale_backup();
        if !args.live {
            // Demo data exercises the chat list's two transient row states: Alex is typing in the
            // Sunrise Yoga Club group, and a draft is parked in the Maple Street Neighbors group.
            app.session.typing_names.insert(3, "Alex".to_owned());
            app.conversation
                .composer
                .chat_drafts
                .insert(6, "Can we move the block cleanup to Saturday?".to_owned());
        }
        if app.shell.debug.mode {
            core::debug::set_debug(true);
            app.trace_push("ui", "debug mode on (banner + inspector + tracing)", None);
        }
        if args.live {
            app.start_live(egui_ctx, args.fake_backend, args.fake_linked);
            if !args.screen_explicit {
                // A plain launch lands on the link screen until the backend reports a linked session; the
                // Connected event then moves to Chats on its own (see live.rs). An explicit --screen always wins.
                app.shell.screen = Screen::Connect;
                // Session-restore gate: with a stored session, the link screen's
                // pairing composition must never paint, not even for one frame: the shell
                // holds the first paint on the restoring spinner until the backend's outcome is known. A start failure owns the connect screen instead.
                if app.session.stored_session
                    && app.session.live_start_error.is_none()
                    && app.session.live.is_some()
                {
                    app.session.restore_gate = Some(std::time::Instant::now());
                }
            }
        }
        if args.calls_join_link_preview {
            // QA hook: resolve the seeded fake call link, so
            // the screenshot captures the join dialog's preview
            // state once the backend's answer lands.
            app.start_call_link_preview();
        }
        if let Some(id) = args.select_chat {
            // The demo announcement chat can be selected directly (screenshots,
            // debugging): it takes the detached slot, never a chat-list place.
            if !app.session.live_mode && id == core::model::demo_announcement_chat().id {
                let mut announcement = core::model::demo_announcement_chat();
                announcement.messages = core::model::demo_announcement_messages();
                app.conversation.detached_chat = Some(announcement);
            }
            if app.chatlist.chats.iter().any(|c| c.id == id)
                || app.conversation.detached_chat.as_ref().is_some_and(|c| c.id == id)
            {
                app.select_chat_now(id);
            } else if app.session.live_mode {
                // Live chats arrive via backend events; defer.
                app.chatlist.pending_select_chat = Some(id);
            }
        }
        if let Some(id) = args.community {
            // QA hook: open the community home when it resolves,
            // so screenshots can reach it without a click.
            if app.communities().iter().any(|c| c.id == id) {
                app.panels.open_community = Some(id);
            } else if app.session.live_mode {
                // Live communities derive from the chat list, which the deferred archive load fills after
                // startup; the load's completion resolves this.
                app.chatlist.pending_community = Some(id);
            }
        }
        if let Some(kind) = args.confirm {
            // QA hook: park a confirmation dialog over the
            // selected chat (or the first chat when none is
            // selected), so the rig can capture the shared
            // confirmation chrome without clicking through.
            let target = app
                .chatlist
                .chats
                .iter()
                .find(|c| c.id == app.chatlist.selected_chat)
                .or_else(|| app.chatlist.chats.first())
                .map(|c| (c.id, c.title.clone()));
            if let Some((chat_id, name)) = target {
                app.shell.ui_confirm = Some(match kind {
                    "clear" => UiConfirm::ClearChat { chat_id, name },
                    "report" => UiConfirm::ReportSpam { chat_id, msg_id: 1, name },
                    _ => UiConfirm::DeleteChat { chat_id, name },
                });
            }
        }
        if let Some(query) = &args.search {
            // QA hook: seed the chat list's search field.
            app.chatlist.search = query.clone();
        }
        if let Some(query) = &args.chat_search {
            // QA hook: open the in-chat search panel with a query already typed. The session is bound to the
            // selected chat here, or its reset clears the query.
            app.open_chat_search();
            app.conversation.chat_search.chat_id = app.chatlist.selected_chat;
            app.conversation.chat_search.query = query.clone();
        }
        if args.catalog {
            // QA hook: stage the business catalog open in the
            // profile dock (performed on its first draw).
            app.panels.business.catalog_qa_open = true;
        }
        if args.own_business_editor {
            // QA hook: stage the own business profile editor
            // open inside the Edit profile panel (performed
            // once the own profile fetch lands).
            app.panels.business.own_editor_qa_open = true;
        }
        if let Some(section) = &args.gallery {
            // QA hook: open the profile dock on a gallery section.
            app.panels.gallery_section = Some(match section.as_str() {
                "links" => GallerySection::Links,
                "docs" => GallerySection::Docs,
                _ => GallerySection::Media,
            });
            app.panels.profile_open = true;
        }
        app.apply_media_hub_args(args.media_hub_state);
        if args.disappearing {
            // QA hook: open the profile dock on the
            // disappearing-messages panel.
            app.shell.disappearing_open = true;
            app.panels.profile_open = true;
        }
        if let Some(path) = &args.stage {
            // QA hook: stage a file in the selected chat's
            // composer.
            app.stage_files(egui_ctx, vec![std::path::PathBuf::from(path)]);
        }
        if args.editor {
            // QA hook: open the photo editor on the first
            // staged photo.
            app.open_photo_editor(0);
        }
        // macOS delivers links as Apple Events outside any egui
        // pass: the handler wakes the app through this repaint
        // request, so the hidden-window pass drains a queued
        // link instead of waiting for the window to be shown.
        #[cfg(target_os = "macos")]
        macos_url::set_repaint_callback(Some(std::sync::Arc::new({
            let ctx = egui_ctx.clone();
            move || ctx.request_repaint()
        })));
        // The file counterpart of that wake: a link the second
        // process left in the inbox cannot request a repaint
        // itself, so the watcher thread watches for it.
        crate::deep_link::start_inbox_watcher(egui_ctx);
        app
    }

    /// Joins a community group offered in a community home's Other groups section. A no-op when the group was already
    /// joined or is already in the chat list. Otherwise the group is recorded as joined and, when it is not listed yet, its
    /// demo chat value is pushed with its demo messages so it
    /// behaves like any other listed group. Live mode has no
    /// other groups, so nothing resolves there.
    pub(crate) fn join_community_group(&mut self, chat_id: u64) {
        if self.session.live_mode {
            return;
        }
        // A known other-group id is recorded as joined BEFORE the
        // already-listed early return below, so home resolution
        // can never show a listed group under Other groups.
        let was_joined = self.panels.joined_community_groups.contains(&chat_id);
        let is_other_group =
            core::model::demo_communities().iter().any(|c| c.other_group_ids.contains(&chat_id));
        if is_other_group {
            self.panels.joined_community_groups.insert(chat_id);
        }
        if was_joined {
            return;
        }
        if self.chatlist.chats.iter().any(|c| c.id == chat_id) {
            return;
        }
        let mut found: Option<Chat> = None;
        for community in core::model::demo_communities() {
            if let Some(c) = core::model::demo_community_other_groups(community.id)
                .into_iter()
                .find(|c| c.id == chat_id)
            {
                found = Some(c);
                break;
            }
        }
        let Some(mut chat) = found else {
            return;
        };
        chat.messages = core::model::demo_messages_for(chat_id);
        chat.sync_preview_from_last();
        self.chatlist.chats.push(chat);
    }

    /// Demo mode: writes the open conversation (the working copy)
    /// back into the store copy of the chat being left: the listed
    /// chat, or the detached announcement chat when the listed one
    /// does not hold it. Every chat-switch path in demo mode goes
    /// through this one helper so the rule cannot drift. Live mode
    /// keeps its conversation in the session and archive, so this is a no-op there.
    pub(crate) fn write_back_conversation(&mut self, leaving: u64) {
        if self.session.live_mode {
            return;
        }
        if let Some(old) = self.chatlist.chats.iter_mut().find(|c| c.id == leaving) {
            old.messages = self.conversation.conversation.clone();
        } else if let Some(old) =
            self.conversation.detached_chat.as_mut().filter(|c| c.id == leaving)
        {
            old.messages = self.conversation.conversation.clone();
        }
    }

    /// Whether a message id belongs to the OPEN conversation.
    /// Message ids are unique per chat in both modes (demo ids
    /// are namespaced per chat, live ids are derived from the
    /// chat JID and the protocol id), so membership is an
    /// identity check: an id minted in another chat is never
    /// found here. Send paths that resolve a composer target
    /// against global maps (the edit command, the wire quote)
    /// gate on this, so a target can never be paired with the
    /// wrong chat even if the per-chat parking is bypassed.
    pub(crate) fn in_open_conversation(&self, msg_id: u64) -> bool {
        self.conversation.conversation.iter().any(|m| m.id == msg_id)
    }

    /// The excerpt a quote of `msg_id` must carry if it is
    /// used now: the target's CURRENT body in the open conversation, not the snapshot parked in
    /// `composer.reply_to` when the reply was armed. A message
    /// edited since the reply was armed quotes its edited
    /// text, and a message deleted for everyone since then
    /// quotes the placeholder its tombstone carries, never
    /// the wiped text itself: the parked snapshot would
    /// smuggle a deleted body onto the wire inside the quote
    /// (and into the local echo), defeating the deletion for
    /// every recipient. A target outside the open
    /// conversation keeps the parked snapshot; the send paths
    /// apply their own boundary checks to it.
    pub(crate) fn quote_excerpt_now(&self, msg_id: u64, snapshot: &str) -> String {
        match self.conversation.conversation.iter().find(|m| m.id == msg_id) {
            // A deleted row quotes its tombstone, never its
            // body: the revoke normally replaces the body with
            // the placeholder, but a late edit landing after
            // the revoke can write text back into the row
            // without clearing the flag, and that text was
            // wiped on purpose. The words are the ones the bubble itself paints for such a row.
            Some(m) if m.deleted && !m.deleted_by_sender => "This message was deleted".to_owned(),
            Some(m) => m.body.chars().take(80).collect(),
            None => snapshot.to_owned(),
        }
    }

    /// Moves the composer state between chats: everything the
    /// composer holds for the chat being left (the draft text,
    /// staged files and their caption, the quote and edit
    /// targets, the poll and location drafts) is parked under
    /// that chat, and whatever was parked for the chat being
    /// entered is restored. Every chat switch runs this (the
    /// chat list directly, every other path through
    /// `select_chat_now`), so composer state follows its chat
    /// on every route and can never leak into the conversation
    /// that happens to be open next. A voice recording is the
    /// one composer-adjacent state that does not park: it
    /// belongs to the chat it was started in, so a switch
    /// cancels it instead (see below).
    pub(crate) fn switch_composer_chat(&mut self, previous: u64, next: u64) {
        if previous == next {
            return;
        }
        // A recording in progress is cancelled by the switch,
        // through the same path as the composer's cancel
        // button: the recorder is dropped, its capture thread
        // stops and the partial take is discarded. Parking the
        // take instead would let it be finished into the chat
        // that happens to be open next, a wrong-recipient
        // hazard; cancelling matches WhatsApp's own behavior.
        self.cancel_recording();
        // The draft text keeps its existing parking rule (an
        // empty draft leaves no entry; the chat list's Draft row
        // state reads the same map).
        let leaving = std::mem::take(&mut self.conversation.composer.draft);
        if leaving.trim().is_empty() {
            self.conversation.composer.chat_drafts.remove(&previous);
        } else {
            self.conversation.composer.chat_drafts.insert(previous, leaving);
        }
        self.conversation.composer.draft =
            self.conversation.composer.chat_drafts.remove(&next).unwrap_or_default();
        // The attachments park as one bundle; a chat with
        // nothing attached leaves no entry behind.
        let parked = ParkedComposer {
            staged: std::mem::take(&mut self.conversation.composer.staged),
            staged_caption: std::mem::take(&mut self.conversation.composer.staged_caption),
            reply_to: self.conversation.composer.reply_to.take(),
            comment_to: self.conversation.composer.comment_to.take(),
            editing_id: self.conversation.composer.editing_id.take(),
            poll_draft: self.conversation.composer.poll_draft.take(),
            location_draft: self.conversation.composer.location_draft.take(),
            event_draft: self.conversation.composer.event_draft.take(),
            mentions: std::mem::take(&mut self.conversation.composer.mentions),
        };
        self.conversation.composer.staged_chat = None;
        if parked.is_empty() {
            self.conversation.composer.chat_parked.remove(&previous);
        } else {
            self.conversation.composer.chat_parked.insert(previous, parked);
        }
        if let Some(parked) = self.conversation.composer.chat_parked.remove(&next) {
            self.conversation.composer.staged = parked.staged;
            self.conversation.composer.staged_caption = parked.staged_caption;
            self.conversation.composer.reply_to = parked.reply_to;
            self.conversation.composer.comment_to = parked.comment_to;
            self.conversation.composer.editing_id = parked.editing_id;
            self.conversation.composer.poll_draft = parked.poll_draft;
            self.conversation.composer.location_draft = parked.location_draft;
            self.conversation.composer.event_draft = parked.event_draft;
            self.conversation.composer.mentions = parked.mentions;
            if !self.conversation.composer.staged.is_empty() {
                self.conversation.composer.staged_chat = Some(next);
            }
        }
    }

    /// Selects a chat and loads its conversation (live: from the
    /// archive; demo: the chat's messages). Selection alone never
    /// marks anything read: in live mode the unread badge and the
    /// protocol receipts both wait for a real read action in the
    /// conversation (the newest messages presented at the bottom
    /// of a focused window, a scroll to them, the composer, a
    /// sent reply), which flushes them together via
    /// `note_read_engagement`. The `mark_selected_chat_read` call
    /// below is gate-safe: without engagement it sends nothing.
    pub(crate) fn select_chat_now(&mut self, id: u64) {
        // The switch fade is armed here; the conversation draw
        // starts it on the next frame (it owns the egui clock).
        self.shell.anim.chat_fade_pending = true;
        // Selecting a chat opens it: in the single-pane layout
        // this is what brings the conversation on screen over
        // the list (the two-pane layout ignores the flag).
        self.shell.conversation_open = true;
        // The composer state belongs to the chat being left:
        // park it and restore the target chat's before anything
        // else observes the new selection.
        let previous = self.chatlist.selected_chat;
        self.switch_composer_chat(previous, id);
        self.chatlist.selected_chat = id;
        // The unread count at open time, from the chat store or
        // the detached slot: captured before the demo branch
        // below clears the detached badge, so the divider
        // snapshot still sees it.
        let unread = self
            .chatlist
            .chats
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.unread)
            .or_else(|| {
                self.conversation.detached_chat.as_ref().filter(|c| c.id == id).map(|c| c.unread)
            })
            .unwrap_or(0);
        if self.session.live_mode {
            self.sync_conversation();
            // Opening a conversation warms its send caches, so
            // the first send typed here does not pay the cold
            // preparatory queries inline (fire-and-forget).
            self.warm_chat_cache(id);
            self.mark_selected_chat_read();
            // Opening a chat arms its older-history trigger
            // (design standard section 22): a conversation that
            // opens at its top may ask the phone for the page
            // before it.
            if let Some(session) = &mut self.session.live {
                session.history_armed.insert(id);
            }
            // A channel opens on its backend record: live
            // updates armed and the newest history page
            // fetched (the roster alone only carries the
            // latest post).
            let is_channel = self
                .chatlist
                .chats
                .iter()
                .find(|c| c.id == id)
                .is_some_and(|c| c.kind == core::model::ChatKind::Channel);
            if is_channel {
                self.open_channel(id);
            }
        } else {
            // The detached slot (the community announcement chat)
            // loads exactly like a listed chat; it is only the
            // chat list that never sees it.
            self.conversation.conversation = self
                .chatlist
                .chats
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.messages.clone())
                .or_else(|| {
                    self.conversation
                        .detached_chat
                        .as_ref()
                        .filter(|c| c.id == id)
                        .map(|c| c.messages.clone())
                })
                .unwrap_or_default();
            // Opening the detached chat clears its badge, like
            // opening a listed chat does on the chat-list path;
            // without this the announcement badge could never
            // clear, since the list never renders the slot.
            if let Some(detached) = self.conversation.detached_chat.as_mut().filter(|c| c.id == id)
            {
                detached.unread = 0;
            }
        }
        // Snapshot the unread divider for the newly opened chat:
        // the count and position are frozen now, so the
        // read-by-action flush clearing the badge as the user
        // engages does not move or remove the divider mid-view.
        self.conversation.unread_divider =
            unread_divider_for(unread, &self.conversation.conversation);
    }

    /// Runs feature code with panic containment: if the feature
    /// panics, a notice is shown instead of the panic taking the
    /// whole app down. Features are built in with no switch,
    /// so containment only drops the value and
    /// reports; the feature stays available for the next call.
    ///
    /// `AssertUnwindSafe` is sound here because the closure only reads
    /// app state to compute a value; after a caught panic no value
    /// crosses the boundary, so no inconsistent state is observed
    /// afterwards.
    pub(crate) fn guard_feature<T>(
        &mut self,
        feature_id: &str,
        f: impl FnOnce(&Self) -> T,
    ) -> Option<T> {
        let this: &Self = self;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(this)));
        if let Ok(value) = result {
            Some(value)
        } else {
            self.shell.notice = Some(Notice::error(format!(
                "The {feature_id} feature crashed. \
                 The rest of whatNext is unaffected."
            )));
            None
        }
    }

    pub(crate) fn tokens(&self) -> Tokens {
        self.shell.tokens
    }

    /// The token set the current Appearance state resolves to:
    /// the built-in scheme for the choice, with the calibration
    /// sliders and the app's glow stamp applied.
    pub(crate) fn base_tokens(&self) -> Tokens {
        resolve_tokens(
            self.shell.theme_choice.resolve(true) == ThemeId::Dark,
            self.settings.saturation,
            self.settings.contrast,
            self.settings.treatment_override,
        )
    }

    pub(crate) fn apply_theme_choice(&mut self, ctx: &egui::Context) {
        let target = self.base_tokens();
        // The change crossfades over the canonical theme span
        // (design standard): the shell blends tokens from the
        // current set to the target across frames. Motion Off
        // snaps, as it does for every animation.
        if self.settings.motion == crate::motion::MotionSetting::Off {
            self.shell.tokens = target;
            self.shell.theme_fade_from = None;
            self.shell.theme_fade_target = None;
            self.shell.theme_fade_start = None;
        } else {
            self.shell.theme_fade_from = Some(self.shell.tokens);
            self.shell.theme_fade_target = Some(target);
            self.shell.theme_fade_start = Some(std::time::Instant::now());
            ctx.request_repaint();
        }
        apply_visuals(ctx, self.shell.tokens);
    }

    /// Advances the theme crossfade by one frame, called from
    /// the shell before anything paints. Returns nothing; at
    /// rest it is a no-op.
    pub(crate) fn step_theme_fade(&mut self, ctx: &egui::Context) {
        let (Some(from), Some(target), Some(start)) =
            (self.shell.theme_fade_from, self.shell.theme_fade_target, self.shell.theme_fade_start)
        else {
            return;
        };
        // The span runs through the motion setting, so Reduced
        // shortens the crossfade and Off finishes it at once,
        // like every other duration in the app.
        let span = self.settings.motion.duration(crate::motion::dur::THEME) / 1000.0;
        let p = if span <= 0.0 {
            1.0
        } else {
            (start.elapsed().as_secs_f64() / span).clamp(0.0, 1.0) as f32
        };
        if p >= 1.0 {
            self.shell.tokens = target;
            self.shell.theme_fade_from = None;
            self.shell.theme_fade_target = None;
            self.shell.theme_fade_start = None;
        } else {
            self.shell.tokens =
                from.blend(&target, crate::motion::ease_out_cubic(f64::from(p)) as f32);
            ctx.request_repaint();
        }
    }

    pub(crate) fn selected(&self) -> &Chat {
        self.chatlist
            .chats
            .iter()
            .find(|c| c.id == self.chatlist.selected_chat)
            .or_else(|| {
                self.conversation
                    .detached_chat
                    .as_ref()
                    .filter(|c| c.id == self.chatlist.selected_chat)
            })
            .or_else(|| self.chatlist.chats.first())
            .unwrap_or(&self.chatlist.fallback_chat)
    }

    /// Whether the selected chat is a member of the list the
    /// current screen shows. Always true outside the filtered
    /// list destinations; on Channels, Groups and Archived the
    /// selected chat must pass that destination's filter. The
    /// shell uses this to keep the two panes in agreement: a
    /// selection outside the filter shows the empty conversation
    /// placeholder instead of a foreign chat. The selection
    /// itself is never changed by this check, so returning to
    /// the plain Chats list reopens the same chat.
    pub(crate) fn selection_in_current_filter(&self) -> bool {
        if !self.shell.screen.is_filtered_list() {
            return true;
        }
        let filter = self.shell.screen.filter();
        self.chatlist
            .chats
            .iter()
            .find(|c| c.id == self.chatlist.selected_chat)
            .is_some_and(|c| filter.matches(c))
            || self
                .conversation
                .detached_chat
                .as_ref()
                .is_some_and(|c| c.id == self.chatlist.selected_chat && filter.matches(c))
    }
}
