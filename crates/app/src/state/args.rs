//! Command line arguments and the QA treatment overrides.

use super::*;

/// The QA treatment overrides: hidden flags
/// that restamp the surface-vitality treatment for one run so
/// candidate captures can sweep emboss strength, ladder
/// separation, and neutral warmth. All unset is the shipped
/// treatment.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TreatmentOverride {
    /// QA hook (--emboss off|subtle|light|medium).
    emboss: Option<core::theme::EmbossStrength>,
    /// QA hook (--ladder 1|1.5|2), as a multiplier times 100.
    ladder_x100: Option<u16>,
    /// QA hook (--warmth cool|neutral|warm).
    warmth: Option<core::theme::Warmth>,
}

impl TreatmentOverride {
    /// The effective treatment for a scheme: the shipped
    /// treatment with this run's overrides applied.
    fn effective(self, dark: bool) -> core::theme::Treatment {
        let mut treatment = core::theme::Treatment::for_scheme(dark);
        if let Some(strength) = self.emboss {
            treatment = treatment.with_strength(strength, dark);
        }
        if let Some(ladder_x100) = self.ladder_x100 {
            treatment.ladder_separation_x100 = ladder_x100;
        }
        if let Some(warmth) = self.warmth {
            treatment.warmth = warmth;
        }
        treatment
    }
}

/// Resolves the active token source to a token set: the
/// built-in scheme for `dark`, the fixed native table (there
/// is no user seed and there are no other token sources; the
/// named presets were retired with the theme simplification).
/// The calibration adjust and the app's glow stamp apply over
/// the scheme, and the effective treatment is stamped over it
/// too.
pub(crate) fn resolve_tokens(
    dark: bool,
    saturation: f32,
    contrast: f32,
    treatment_override: TreatmentOverride,
) -> Tokens {
    let treatment = treatment_override.effective(dark);
    let scheme = if dark { Tokens::dark() } else { Tokens::light() };
    scheme.with_treatment(treatment).adjust(saturation, contrast).with_glow(false)
}

#[derive(Debug, Clone)]
pub(crate) struct Args {
    pub(crate) theme: ThemeId,
    pub(crate) screen: Screen,
    pub(crate) open_viewonce: bool,
    pub(crate) demo_draft: bool,
    pub(crate) settings_search: Option<String>,
    pub(crate) scroll_top: bool,
    /// QA hook (--community-scroll <px>): vertical scroll offset
    /// for the community home (screenshots of its lower sections).
    pub(crate) community_scroll: f32,
    pub(crate) pair_code: bool,
    /// QA hook (--country-picker): open the connect form's
    /// country picker (screenshots).
    pub(crate) country_picker: bool,
    /// QA hook (--pair-form): open the connect screen on the
    /// phone-number form, before any code is requested
    /// (screenshots).
    pub(crate) pair_form: bool,
    pub(crate) account_menu: bool,
    /// QA hook (--search <text>): seed the chat list's search
    /// field (screenshots of the global search results).
    pub(crate) search: Option<String>,
    /// QA hook (--chat-search <text>): open the in-chat search
    /// strip with this query (screenshots).
    pub(crate) chat_search: Option<String>,
    /// QA hook (--gallery media|links|docs): open the profile
    /// dock on a gallery section (screenshots).
    pub(crate) gallery: Option<String>,
    /// QA hooks (--media-hub, --media-hub-search, --media-hub-select):
    /// open the global media hub overlay (0 closed, 1 open, 2 search, 3 select).
    pub(crate) media_hub_state: u8,
    /// QA hook (--disappearing): open the profile dock on the
    /// disappearing-messages panel (screenshots).
    pub(crate) disappearing: bool,
    /// QA hook (--catalog): open the profile dock on the
    /// selected business chat's catalog (screenshots).
    pub(crate) catalog: bool,
    /// QA hook (--own-business-editor): open Settings on the
    /// Edit profile panel with the own business profile
    /// editor open (screenshots; pairs with --fake-backend
    /// --fake-linked and the fake business fixture).
    pub(crate) own_business_editor: bool,
    /// QA hook (--stage <path>): stage this file in the
    /// selected chat's composer (screenshots).
    pub(crate) stage: Option<String>,
    /// QA hook (--editor): open the photo editor on the staged
    /// photo (screenshots; pairs with --stage).
    pub(crate) editor: bool,
    pub(crate) live: bool,
    pub(crate) screen_explicit: bool,
    pub(crate) fake_backend: bool,
    pub(crate) fake_linked: bool,
    pub(crate) saturation: f32,
    pub(crate) contrast: f32,
    /// QA hooks for the candidate captures
    /// (--emboss / --ladder / --warmth): restamp the surface
    /// treatment for this run only; nothing persists.
    pub(crate) treatment_override: TreatmentOverride,
    pub(crate) debug: bool,
    pub(crate) select_chat: Option<u64>,
    pub(crate) scroll_to: Option<usize>,
    pub(crate) picker: Option<String>,
    pub(crate) profile: bool,
    /// QA hook (--verify): open the profile dock on the
    /// verify-security-code panel (screenshots).
    pub(crate) verify: bool,
    /// QA hook (--dock-starred): open the profile dock on its
    /// starred-messages page (screenshots).
    pub(crate) dock_starred: bool,
    /// QA hook (--chat-lock): open the profile dock on its
    /// chat lock page (screenshots).
    pub(crate) chat_lock: bool,
    pub(crate) header_menu: bool,
    /// QA hook (--community <id>): open this community's home, so
    /// a screenshot can show it without clicking through.
    pub(crate) community: Option<u64>,
    /// QA hook (--calls-filter missed): open the Calls panel
    /// with its Missed chip active (screenshots).
    pub(crate) calls_missed: bool,
    /// QA hook (--calls-picker): open the Calls panel's new
    /// call contact picker (screenshots).
    pub(crate) calls_picker: bool,
    /// QA hook (--lock-prompt): open the locked-folder code
    /// prompt over the chat list (screenshots).
    pub(crate) lock_prompt: bool,
    /// QA hook (--locked-open): start with the locked
    /// folder's gate passed (screenshots; the folder still
    /// needs a lock code to exist in the data home).
    pub(crate) locked_open: bool,
    /// QA hook (--blocked): open Settings on the
    /// blocked-contacts page (screenshots).
    pub(crate) blocked_page: bool,
    /// QA hook (--privacy-page <key>): open Settings >
    /// Privacy on one of its sub-pages (screenshots).
    pub(crate) privacy_page: Option<&'static str>,
    /// QA hook (--new-chat): open the unified new-chat popup
    /// on its contact picker step (screenshots).
    pub(crate) new_chat_open: bool,
    /// QA hook (--new-contact): open the unified new-chat
    /// popup on its new-contact form step (screenshots).
    pub(crate) new_contact_form: bool,
    /// QA hook (--new-group): open the unified new-chat popup
    /// on the new-group flow's participant picker step
    /// (screenshots).
    pub(crate) new_group: bool,
    /// QA hook (--new-group-info): open the new-group flow on
    /// its group-info step with one participant picked
    /// (screenshots).
    pub(crate) new_group_info: bool,
    /// QA hook (--error-notice): seed a standing Error notice
    /// (screenshots of the error banner and its actions).
    pub(crate) error_notice: bool,
    /// QA hook (--empty-communities): report no communities
    /// at all (screenshots of the Communities empty state).
    pub(crate) empty_communities: bool,
    /// A deep link handed over by the OS as a positional
    /// argument (a `whatNext://` or legacy `whatNext://`
    /// URL), captured raw; the link parser validates it at the
    /// point of use.
    pub(crate) deep_link: Option<String>,
}

impl Args {
    /// Test constructor for code outside this module: the
    /// plain demo dataset (no live session, no backend), the
    /// same state this module's own tests build by setting
    /// `live = false` directly.
    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        let mut args = Self::parse();
        args.live = false;
        args
    }

    pub(crate) fn parse() -> Self {
        let argv: Vec<String> = std::env::args().collect();
        let mut args = Self {
            theme: ThemeId::Dark,
            screen: Screen::Chats,
            open_viewonce: false,
            demo_draft: false,
            settings_search: None,
            scroll_top: false,
            community_scroll: 0.0,
            pair_code: false,
            country_picker: false,
            pair_form: false,
            account_menu: false,
            search: None,
            chat_search: None,
            gallery: None,
            media_hub_state: 0,
            disappearing: false,
            catalog: false,
            own_business_editor: false,
            stage: None,
            editor: false,
            // Live is the default: an installed copy opens as the
            // real client (link screen or the stored session).
            // Demo data is opt-in via --demo only.
            live: true,
            screen_explicit: false,
            fake_backend: false,
            fake_linked: false,
            debug: false,
            select_chat: None,
            scroll_to: None,
            picker: None,
            profile: false,
            verify: false,
            dock_starred: false,
            chat_lock: false,
            header_menu: false,
            community: None,
            calls_missed: false,
            calls_picker: false,
            lock_prompt: false,
            locked_open: false,
            blocked_page: false,
            privacy_page: None,
            new_chat_open: false,
            new_contact_form: false,
            new_group: false,
            new_group_info: false,
            error_notice: false,
            empty_communities: false,
            deep_link: None,
            saturation: 1.0,
            contrast: 1.0,
            treatment_override: TreatmentOverride::default(),
        };
        let mut i = 0;
        while i < argv.len() {
            match argv[i].as_str() {
                "--theme" => {
                    if let Some(v) = argv.get(i + 1) {
                        // A scheme name; a retired preset name
                        // degrades to Dark through the same parse
                        // (see ThemeId::parse).
                        args.theme = ThemeId::parse(v).unwrap_or(args.theme);
                        i += 1;
                    }
                }
                "--seed" => {
                    if let Some(_v) = argv.get(i + 1) {
                        // The seed system is retired: appearance
                        // is theme-based now. The flag stays
                        // accepted and ignored for the QA scripts
                        // that pass it.
                        i += 1;
                    }
                }
                "--emboss" => {
                    if let Some(v) = argv.get(i + 1) {
                        args.treatment_override.emboss = match v.as_str() {
                            "off" => Some(core::theme::EmbossStrength::Off),
                            "subtle" => Some(core::theme::EmbossStrength::Subtle),
                            "light" => Some(core::theme::EmbossStrength::Light),
                            "medium" => Some(core::theme::EmbossStrength::Medium),
                            _ => args.treatment_override.emboss,
                        };
                        i += 1;
                    }
                }
                "--ladder" => {
                    if let Some(v) = argv.get(i + 1) {
                        args.treatment_override.ladder_x100 = match v.as_str() {
                            "1" => Some(100),
                            "1.5" => Some(150),
                            "2" => Some(200),
                            _ => args.treatment_override.ladder_x100,
                        };
                        i += 1;
                    }
                }
                "--warmth" => {
                    if let Some(v) = argv.get(i + 1) {
                        args.treatment_override.warmth = match v.as_str() {
                            "cool" => Some(core::theme::Warmth::Cool),
                            "neutral" => Some(core::theme::Warmth::Neutral),
                            "warm" => Some(core::theme::Warmth::Warm),
                            _ => args.treatment_override.warmth,
                        };
                        i += 1;
                    }
                }
                "--screen" => {
                    if let Some(v) = argv.get(i + 1) {
                        args.screen = Screen::parse(v).unwrap_or(args.screen);
                        args.screen_explicit = true;
                        i += 1;
                    }
                }
                "--calls-filter" => {
                    if let Some(v) = argv.get(i + 1) {
                        args.calls_missed = v == "missed";
                        i += 1;
                    }
                }
                "--calls-picker" => {
                    args.calls_picker = true;
                }
                "--lock-prompt" => {
                    args.lock_prompt = true;
                }
                "--locked-open" => {
                    args.locked_open = true;
                }
                "--blocked" => {
                    args.blocked_page = true;
                }
                "--privacy-page" => {
                    // QA hook: open Settings > Privacy on the
                    // named sub-page (screenshots). Unknown
                    // keys are ignored, like every QA hook.
                    if let Some(v) = argv.get(i + 1) {
                        args.privacy_page = match v.as_str() {
                            "last_seen" => Some("last_seen"),
                            "profile" => Some("profile"),
                            "about" => Some("about"),
                            "groups" => Some("groups"),
                            "calls" => Some("calls"),
                            "status" => Some("status"),
                            "timer" => Some("timer"),
                            "app_lock" => Some("app_lock"),
                            _ => None,
                        };
                    }
                }
                "--new-chat" => {
                    args.new_chat_open = true;
                }
                "--new-contact" => {
                    args.new_contact_form = true;
                }
                "--new-group" => {
                    args.new_group = true;
                }
                "--new-group-info" => {
                    args.new_group_info = true;
                }
                "--error-notice" => {
                    args.error_notice = true;
                }
                "--empty-communities" => {
                    args.empty_communities = true;
                }
                "--demo" => {
                    // Offline demo dataset, no network, no backend.
                    // The only way into demo mode; a plain launch is
                    // always the real client.
                    args.live = false;
                }
                "--demo-draft" => {
                    args.demo_draft = true;
                }
                "--scroll-top" => {
                    // Open the conversation at the top instead of
                    // sticking to the newest message (screenshots).
                    args.scroll_top = true;
                }
                "--community-scroll" => {
                    // QA hook: open the community home scrolled
                    // (screenshots of its lower sections).
                    if let Some(v) = argv.get(i + 1) {
                        args.community_scroll = v.parse().unwrap_or(0.0);
                        i += 1;
                    }
                }
                "--settings-search" => {
                    // Seed the Settings search field (screenshots).
                    if let Some(v) = argv.get(i + 1) {
                        args.settings_search = Some(v.clone());
                        i += 1;
                    }
                }
                "--search" => {
                    // Seed the chat list's search field
                    // (screenshots of the global search results).
                    if let Some(v) = argv.get(i + 1) {
                        args.search = Some(v.clone());
                        i += 1;
                    }
                }
                "--chat-search" => {
                    // Open the in-chat search strip with a query
                    // (screenshots).
                    if let Some(v) = argv.get(i + 1) {
                        args.chat_search = Some(v.clone());
                        i += 1;
                    }
                }
                "--gallery" => {
                    // Open the profile dock on a gallery section
                    // (screenshots).
                    if let Some(v) = argv.get(i + 1) {
                        args.gallery = Some(v.clone());
                        i += 1;
                    }
                }
                "--media-hub" => args.media_hub_state = 1,
                "--media-hub-search" => args.media_hub_state = 2,
                "--media-hub-select" => args.media_hub_state = 3,
                "--stage" => {
                    // Stage a file in the selected chat's
                    // composer (screenshots).
                    if let Some(v) = argv.get(i + 1) {
                        args.stage = Some(v.clone());
                        i += 1;
                    }
                }
                "--editor" => {
                    args.editor = true;
                }
                "--open-viewonce" => {
                    args.open_viewonce = true;
                }
                "--pair-code" => {
                    args.pair_code = true;
                }
                "--country-picker" => {
                    args.country_picker = true;
                }
                "--pair-form" => {
                    args.pair_form = true;
                }
                "--account-menu" => {
                    args.account_menu = true;
                }
                "--live" => {
                    args.live = true;
                }
                "--fake-backend" => {
                    // Live mode against the deterministic fake backend
                    // (implies --live; --fake-linked completes pairing).
                    args.live = true;
                    args.fake_backend = true;
                }
                "--fake-linked" => {
                    args.fake_linked = true;
                }
                "--select-chat" => {
                    if let Some(v) = argv.get(i + 1) {
                        args.select_chat = v.parse().ok();
                        i += 1;
                    }
                }
                "--scroll-to" => {
                    // QA hook: open the selected conversation
                    // located at the Nth message (1-based), the
                    // same locate the search jump uses (screenshots).
                    if let Some(v) = argv.get(i + 1) {
                        args.scroll_to = v.parse().ok();
                        i += 1;
                    }
                }
                "--community" => {
                    // QA hook: open a community home (screenshots).
                    if let Some(v) = argv.get(i + 1) {
                        args.community = v.parse().ok();
                        i += 1;
                    }
                }
                "--profile" => {
                    args.profile = true;
                }
                "--verify" => {
                    args.verify = true;
                    args.profile = true;
                }
                "--dock-starred" => {
                    args.dock_starred = true;
                    args.profile = true;
                }
                "--chat-lock" => {
                    args.chat_lock = true;
                    args.profile = true;
                }
                "--catalog" => {
                    args.catalog = true;
                    args.profile = true;
                }
                "--own-business-editor" => {
                    args.own_business_editor = true;
                }
                "--header-menu" => {
                    args.header_menu = true;
                }
                "--disappearing" => {
                    args.disappearing = true;
                    args.profile = true;
                }
                "--picker" => {
                    // Open the media picker on a tab (screenshots).
                    if let Some(v) = argv.get(i + 1) {
                        args.picker = Some(v.clone());
                        i += 1;
                    }
                }
                "--debug" => {
                    // Opt-in debug mode: banner + inspector +
                    // structured tracing (docs/REAL-TEST-FLOW.md).
                    args.debug = true;
                }
                "--saturation" => {
                    if let Some(v) = argv.get(i + 1) {
                        args.saturation = v.parse().unwrap_or(1.0);
                        i += 1;
                    }
                }
                "--contrast" => {
                    if let Some(v) = argv.get(i + 1) {
                        args.contrast = v.parse().unwrap_or(1.0);
                        i += 1;
                    }
                }
                _ => {
                    // A positional token with a registered link
                    // scheme is a deep link the OS handed over;
                    // every other unknown token stays ignored,
                    // exactly as before.
                    crate::deep_link::capture_arg(&mut args.deep_link, &argv[i]);
                }
            }
            i += 1;
        }
        args
    }
}
