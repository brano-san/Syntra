use super::*;
use super::paint::center;
use Action as A;
mod catalog;
mod about;
pub(super) use about::Destination;
mod fonts;
mod routes;
use routes::Route;
mod controls;
mod providers;
mod applications;
pub(super) use applications::Applications;
pub(super) use providers::FieldKind;
use providers::Value;
mod shortcuts;
mod updates;
pub(super) use updates::{failure as update_failure, recovery as update_recovery};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Page {
    #[default]
    General,
    Appearance,
    Chat,
    Workspace,
    Providers,
    Import,
    Accounts,
    Permissions,
    Hosts,
    Usage,
    Git,
    Alerts,
    Shortcuts,
    Diagnostics,
    About,
}
impl Page {
    pub(super) const ALL: &'static [Self] =
        &[Self::General, Self::Appearance, Self::Chat, Self::Workspace, Self::Providers, Self::Import, Self::Accounts, Self::Permissions, Self::Hosts, Self::Usage, Self::Git, Self::Alerts, Self::Shortcuts, Self::Diagnostics, Self::About];
    pub(super) fn label(self, l: Lang) -> &'static str {
        let (en, ru) = match self {
            Self::General => ("General", "Общие"),
            Self::Appearance => ("Appearance", "Внешний вид"),
            Self::Chat => ("Chat", "Чат"),
            Self::Workspace => ("Tabs and workspace", "Вкладки и панели"),
            Self::Providers => ("Providers", "Провайдеры"),
            Self::Import => ("Import", "Импорт"),
            Self::Accounts => ("Accounts", "Аккаунты"),
            Self::Permissions => ("Permissions", "Разрешения"),
            Self::Hosts => ("Execution environments", "Среды выполнения"),
            Self::Usage => ("Usage and limits", "Лимиты"),
            Self::Git => ("Git", "Git"),
            Self::Alerts => return l.t(L::Notifications),
            Self::Shortcuts => return l.t(L::Shortcuts),
            Self::Diagnostics => ("Diagnostics", "Диагностика"),
            Self::About => ("About Syntra", "О Syntra"),
        };
        if l.0 {
            ru
        } else {
            en
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Select {
    WorkLimit,
    Activity,
    RefreshInterval,
    LimitPolicy,
    Send,
    Theme,
    Language,
    Font,
    InterfaceFont,
    CodeFont,
    Line,
    TableZoom,
    Accent,
    Category,
    Provider(FieldKind),
}
pub(super) fn work_label(limit: WorkingLimit, lang: Lang) -> &'static str {
    match limit {
        WorkingLimit::All if lang.0 => "Все",
        WorkingLimit::All => "All",
        WorkingLimit::Count(n) => ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12"].get(usize::from(n)).copied().unwrap_or("—"),
    }
}

impl Select {
    fn options(self, l: Lang) -> Vec<&'static str> {
        let t = |key| l.t(key);
        match self {
            Self::WorkLimit => WorkingLimit::OPTIONS.into_iter().map(|limit| work_label(limit, l)).collect(),
            Self::Activity if l.0 => vec!["Компактная", "Стандартная", "Подробная"],
            Self::Activity => vec!["Compact", "Standard", "Detailed"],
            Self::LimitPolicy if l.0 => vec!["Всегда спрашивать", "Автоматически продолжать после сброса", "Ничего не делать"],
            Self::LimitPolicy => vec!["Always ask", "Automatically continue after reset", "Do nothing"],
            Self::RefreshInterval if l.0 => vec![t(L::Off), "5 мин", "15 мин", "30 мин", "60 мин"],
            Self::RefreshInterval => vec![t(L::Off), "5 min", "15 min", "30 min", "60 min"],
            Self::Send => vec!["Enter", "Shift + Enter"],
            Self::Theme => vec![t(L::System), t(L::Dark), t(L::Light)],
            Self::Language => Language::OPTIONS.into_iter().map(|locale| l.language_name(locale)).collect(),
            Self::Font | Self::InterfaceFont | Self::CodeFont => Vec::new(),
            Self::TableZoom => vec!["70%", "80%", "90%", "100%", "110%", "120%", "130%", "140%", "150%", "160%", "170%", "180%", "190%", "200%", "210%", "220%", "230%", "240%", "250%"],
            Self::Line => vec!["23", "24", "25", "26"],
            Self::Accent => {
                if l.0 {
                    vec!["Медь", "Небо", "Мята", "Сирень"]
                } else {
                    vec!["Copper", "Sky", "Mint", "Lilac"]
                }
            }
            Self::Provider(_) => Vec::new(),
            Self::Category => Page::ALL.iter().map(|p| p.label(l)).collect(),
        }
    }
    fn index(self, s: &Settings, page: Page) -> usize {
        match self {
            Self::WorkLimit => WorkingLimit::OPTIONS.iter().position(|v| *v == s.working_limit).unwrap_or_default(),
            Self::Activity => s.activity_detail as usize,

            Self::LimitPolicy => s.limit_policy as usize,
            Self::RefreshInterval => Settings::REFRESH_INTERVALS.iter().position(|&n| n == s.refresh_interval()).unwrap_or(1) + 1,
            Self::Send => usize::from(!s.enter_sends),
            Self::Theme => s.theme as usize,
            Self::Language => Language::OPTIONS.iter().position(|v| *v == s.language).unwrap_or_default(),
            Self::Font | Self::InterfaceFont | Self::CodeFont => 0,
            Self::TableZoom => ((s.table_zoom.clamp(70, 250) - 70) / 10) as usize,
            Self::Line => s.appearance.line_height.min(3) as usize,
            Self::Accent => s.appearance.accent.min(3) as usize,
            Self::Category => page as usize,
            Self::Provider(_) => 0,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum RangeKind {
    Width,
    Text,
    Window,
    Sidebar,
    Chat,
    Blur(BlurSurface),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum BlurSurface {
    Window,
    Sidebar,
    Chat,
}
impl RangeKind {
    fn limits(self) -> (u8, u8, u8) {
        if self == Self::Width {
            (68, 110, 1)
        } else if self == Self::Text {
            (80, 150, 5)
        } else if matches!(self, Self::Blur(_)) {
            (0, 100, 1)
        } else {
            (65, 100, 1)
        }
    }
    fn read(self, v: &Settings) -> u8 {
        let (min, max, _) = self.limits();
        match self {
            Self::Text => (v.text_scale * 100.).round() as u8,
            Self::Width => (v.reading_width / 10) as u8,
            Self::Window => v.appearance.background,
            Self::Sidebar => v.appearance.sidebar,
            Self::Chat => v.appearance.conversation,
            Self::Blur(surface) => v.appearance.blur_levels()[surface as usize],
        }
        .clamp(min, max)
    }
    fn ratio(self, v: &Settings) -> f32 {
        let (min, max, _) = self.limits();
        (self.read(v) - min) as f32 / (max - min) as f32
    }
    fn change(self, v: &mut Settings, pct: f32) {
        let (min, max, step) = self.limits();
        let value = (pct / step as f32).round() as u8;
        let value = value.saturating_mul(step).clamp(min, max);
        match self {
            Self::Text => v.text_scale = value as f32 / 100.,
            Self::Width => v.reading_width = u16::from(value) * 10,
            Self::Window => v.appearance.background = value,
            Self::Sidebar => v.appearance.sidebar = value,
            Self::Chat => v.appearance.conversation = value,
            Self::Blur(surface) => {
                let mut levels = v.appearance.blur_levels();
                levels[surface as usize] = value;
                v.appearance.blur_strengths = Some(levels);
                v.appearance.blur = false;
            }
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Setting {
    Page(Page),
    Menu(Select),
    Pick(Select, usize),
    Close,
    Slider(RangeKind),
    Diagnostics(syntra_gfx::diagnostics::Command),
    RevealBackup(usize),
    Step(RangeKind, i8),
    NotifyReplies,
    NotifyErrors,
    NotifyApprovals,
    NotifyDesktop,
    NotifyQuestions,
    NotifySounds,
    NotifyTitles,
    NotifyPreviews,
    NotifyBackground,
    NotifyOthers,
    NotifyQuiet,
    NotifyTest,
    NotifySettings,
    NotifyWorker(WorkerKind),
    ModelTitles,
    ClaudeModelTitles,
    DiscoverHistory,
    PromptSuggestions,
    Restore,
    ContinueInBackground,
    QuitAll,
    Motion,
    WindowAttention,
    Provider(ProviderKind),
    Catalog,
    Inspect(ProviderKind),
    Return,
    History(bool),
    CheckVersion(ProviderKind),
    CancelDownload(u64),
    ExpandInstall,
    DismissInstall,
    SelectInstaller(Option<syntra_core::maintenance::Installer>),
    CheckProvider,
    ProviderDiagnostics,
    InstallLog,
    ClearProgram,
    ConfirmInstall,
    CancelInstall(ProviderKind, u64),
    InspectHost(ProviderKind, usize),
    Transparent,
    Blur,
    ResetBlur,
    Compact,
    FooterProject,
    FooterTarget,
    FooterWorkers,
    FooterModel,
    FooterEffort,
    FooterContext,
    FooterPermissions,
    FooterStatus,
    FooterPet,
    ProcessUsage,
    KeepAwake,
    Shimmer,
    CollapsePrompts,
    Recent,
    Icons,
    AlwaysClose,
    Working,
    Stats,
    Untracked,
    ChatCopies,
    GitTurns,
    Limits,
    AutoRefresh,
    AutoUpdates,
    ProviderUpdates,
    Notes(usize),
    Update(syntra_core::update::Request),
    Countdown,
    Details(usize),
    Bind(usize),
    Reset(usize),
    Defaults,
}
#[derive(Default)]
pub(super) struct State {
    pub(super) page: Page,
    route: Route,
    history: routes::History,
    pub(super) suspended: Option<Box<Popup>>,
    pub(super) menu: Option<(Select, usize)>,
    detail: Option<usize>,
    notes: usize,
    restart_deadline: Option<Instant>,
    restart_stops: Option<Vec<CommandEnvelope>>,
    environment: Option<Target>,
    choices: Vec<(String, Value)>,
    selected: Option<usize>,
    keys: shortcuts::Capture,
    font_names: Vec<String>,
    font_index: Vec<String>,
    choice_scroll: Option<controls::ChoiceScroll>,
    log_scroll: controls::LogScroll,
    font_search: Option<fonts::Search>,
    font_request: Option<u64>,
    pub(super) missing_fonts: [bool; 3],
    pub(super) transparent: bool,
    pub(super) contrast_mode: bool,
    pub(super) system_effects_disabled: bool,
    about_failure: Option<Destination>,
    pub(super) renderer: &'static str,
    pub(super) blur: bool,
    pub(super) regional_blur: bool,
    pub(super) query: bool,
}
impl App {
    pub(super) fn reload_provider_choices(&mut self, provider: ProviderKind) {
        if let Some((Select::Provider(field @ (FieldKind::Model(owner) | FieldKind::Effort(owner))), cursor)) = self.preferences.menu {
            if owner == provider {
                self.open_provider_choices(field, Some(cursor));
            }
        }
    }

    fn open_provider_choices(&mut self, field: FieldKind, cursor: Option<usize>) {
        let (choices, current) = self.provider_choices(field);
        let state = &mut self.preferences;
        let highlighted = cursor.and_then(|i| state.choices.get(i)).and_then(|(_, value)| choices.iter().position(|(_, v)| v == value));
        state.selected = choices.iter().position(|(_, v)| v == &current);
        state.menu = (!choices.is_empty()).then_some((Select::Provider(field), highlighted.or(state.selected).unwrap_or_default()));
        state.choices = choices;
        state.query = false;
    }

    fn inactive_reason(&self, s: Setting) -> Option<&'static str> {
        use Setting::*;
        let v = &self.settings;
        let prefs = &v.notifications;
        let (en, ru) = match s {
            Countdown if !v.show_limits => ("Available when Usage limits is on", "Доступно, когда включены «Лимиты провайдеров»"),
            Menu(Select::RefreshInterval) | Pick(Select::RefreshInterval, _) if !v.auto_refresh => ("Turn on automatic refresh to change the interval", "Доступно, когда включено автообновление лимитов"),
            Menu(Select::WorkLimit) | Pick(Select::WorkLimit, _) if !v.working => ("Turn on the Working section in the sidebar", "Включите раздел «В работе» в боковой панели"),
            Shimmer if v.reduce_motion || !self.motion => ("Unavailable while motion is reduced in the app or system", "Недоступно при уменьшении движения в приложении или системе"),
            Blur if !self.preferences.blur => ("Requires a compatible compositor with system transparency enabled", "Нужна поддержка размытия в системе и включённая прозрачность"),
            Blur if !v.appearance.transparent => ("Turn on transparent backgrounds", "Включите прозрачный фон"),
            Slider(RangeKind::Blur(_)) | Step(RangeKind::Blur(_), _) if !self.preferences.regional_blur || !v.appearance.transparent => {
                ("Per-area blur requires system transparency and a compatible compositor", "Для раздельного размытия нужны системная прозрачность и совместимый композитор")
            }
            Transparent if !self.preferences.transparent => ("Requires a compatible compositor", "Нужна поддержка прозрачности окна"),
            Slider(RangeKind::Window | RangeKind::Sidebar | RangeKind::Chat) | Step(RangeKind::Window | RangeKind::Sidebar | RangeKind::Chat, _) if !self.preferences.transparent || !v.appearance.transparent => {
                ("Turn on transparent backgrounds", "Включите прозрачный фон")
            }
            NotifyBackground | NotifyOthers | NotifySounds | NotifyTitles | NotifyPreviews | NotifyQuiet if !prefs.desktop => ("Turn on desktop notifications", "Включите системные уведомления"),
            NotifyOthers if prefs.background_only => ("Turn off Only in the background", "Отключите режим «Только в фоновом режиме»"),
            NotifyApprovals | NotifyReplies | NotifyErrors | NotifyQuestions | NotifyWorker(_) if !prefs.desktop && !v.window_attention => ("Turn on desktop notifications or window highlighting", "Включите системные уведомления или подсветку окна"),
            Diagnostics(syntra_gfx::diagnostics::Command::Incident) if !syntra_gfx::diagnostics::active() => ("Start a performance trace first", "Сначала включите трассировку производительности"),
            _ => return None,
        };
        Some(if self.lang().0 { ru } else { en })
    }
    pub(super) fn setting(&mut self, s: Setting) {
        self.preferences.choice_scroll = None;
        if let Setting::History(back) = s {
            self.settings_history(back);
            return;
        }
        if self.inactive_reason(s).is_some() {
            self.preferences.menu = None;
            return;
        }
        if let Some(pop) = self.popup.as_mut() {
            if let Some(i) = pop.entries.iter().position(|row| row.action == A::Setting(s)) {
                pop.selected = i;
            }
        }
        if let Setting::Pick(role @ (Select::Font | Select::InterfaceFont | Select::CodeFont), n) = s {
            return self.pick_font(role, n);
        }
        self.close_fonts();
        if let Setting::Menu(Select::Provider(field)) = s {
            self.open_provider_choices(field, None);
            if let Some(popup) = self.popup.as_mut() {
                if let Some(index) = popup.entries.iter().position(|i| matches!(i.action, A::Setting(Setting::Menu(Select::Provider(k))) if k == field)) {
                    popup.selected = index;
                    popup.reveal = true;
                }
            }
            return;
        }
        let state = &mut self.preferences;
        let v = &mut self.settings;
        state.keys = shortcuts::Capture::default();
        state.menu = None;
        use Setting::*;
        if !matches!(s, Catalog | Inspect(_) | InspectHost(..) | Page(_) | Menu(_) | Pick(Select::Category, _) | Close) {
            state.query = false;
        }
        match s {
            Close | History(_) => return,
            RevealBackup(index) => {
                if let Some(copy) = self.history_backups.get(index) {
                    self.effects.push(Effect::OpenResource { target: Target::Local, path: copy.path.clone(), line: None, action: OpenAction::Reveal });
                }
                return;
            }
            Diagnostics(command) => {
                if !syntra_gfx::diagnostics::command(command) {
                    if command == syntra_gfx::diagnostics::Command::Incident && !syntra_gfx::diagnostics::active() {
                        self.error(if self.lang().0 { "Перед отметкой сбоя включите трассировку производительности." } else { "Start a performance trace before marking an incident." });
                    } else {
                        self.error(if self.lang().0 { "Служба диагностики не приняла запрос. Подождите и повторите действие." } else { "Diagnostics did not accept the request. Wait a moment and try again." });
                    }
                }
                self.refresh_choices();
                return;
            }
            Page(p) => return self.category(p),
            Menu(kind @ (Select::Font | Select::InterfaceFont | Select::CodeFont)) => return self.open_fonts(kind),
            Menu(kind) => {
                state.menu = Some((kind, kind.index(v, state.page)));
                return;
            }
            Pick(Select::Category, i) => {
                if let Some(&p) = self::Page::ALL.get(i) {
                    self.category(p)
                }
                return;
            }
            Pick(Select::Provider(field), i) => return self.pick_provider_default(field, i),
            Pick(Select::Theme, n) => {
                v.theme = match n {
                    1 => ThemeChoice::Dark,
                    2 => ThemeChoice::Light,
                    _ => ThemeChoice::System,
                }
            }
            Pick(Select::Language, n) => {
                let Some(&language) = Language::OPTIONS.get(n) else { return };
                v.language = language;
            }
            Pick(Select::Font | Select::InterfaceFont | Select::CodeFont, _) => return,
            Pick(Select::TableZoom, n) => v.table_zoom = 70 + n.min(18) as i16 * 10,
            Pick(Select::Line, n) => v.appearance.line_height = n.min(3) as u8,
            Pick(Select::WorkLimit, n) => {
                if let Some(&limit) = WorkingLimit::OPTIONS.get(n) {
                    v.working_limit = limit;
                    self.navigation.work_rows.clear();
                    self.save_settings();
                }
                return;
            }
            Pick(Select::Activity, n) => {
                use syntra_core::records::ActivityDetail;
                v.activity_detail = match n {
                    0 => ActivityDetail::Compact,
                    2 => ActivityDetail::Detailed,
                    _ => ActivityDetail::Standard,
                };
            }
            Pick(Select::Accent, n) => v.appearance.accent = n.min(3) as u8,
            Slider(k) => return self.setting(Step(k, 1)),
            Step(k, d) => k.change(v, k.read(v) as f32 + d as f32 * k.limits().2 as f32),
            Pick(Select::Send, i) => v.enter_sends = i == 0,
            ModelTitles => v.model_titles = !v.model_titles,
            ClaudeModelTitles => v.claude_model_titles = !v.claude_model_titles,
            DiscoverHistory => {
                v.discover_cli_history = !v.discover_cli_history;
                self.discovered = Default::default();
                self.effects.retain(|e| !matches!(e, Effect::DiscoverHistory { .. }));
            }
            PromptSuggestions => {
                v.prompt_suggestions = !v.prompt_suggestions;
                if !v.prompt_suggestions {
                    for chat in self.chats.values_mut() {
                        chat.prompt_suggestion = None;
                        chat.held_prompt = None;
                    }
                    self.effects.retain(|e| !matches!(e, Effect::SuggestPrompt { .. }));
                }
            }
            NotifyTest => return self.test_notification(),
            NotifySettings => return self.desktop.push(notifications::Request::Settings),
            NotifyDesktop => v.notifications.desktop = !v.notifications.desktop,
            NotifyQuestions => v.notifications.questions = !v.notifications.questions,
            NotifySounds => v.notifications.sounds = !v.notifications.sounds,
            NotifyTitles => v.notifications.titles = Some(!v.notifications.show_titles()),
            NotifyPreviews => {
                v.notifications.titles = Some(v.notifications.show_titles());
                v.notifications.previews = !v.notifications.previews;
            }
            NotifyBackground => v.notifications.background_only = !v.notifications.background_only,
            NotifyOthers => v.notifications.other_chats = !v.notifications.other_chats,
            NotifyQuiet => v.notifications.quiet = !v.notifications.quiet,
            NotifyReplies => v.notifications.replies = !v.notifications.replies,
            NotifyErrors => v.notifications.errors = !v.notifications.errors,
            NotifyApprovals => v.notifications.approvals = !v.notifications.approvals,
            NotifyWorker(WorkerKind::Agent) => v.notifications.agents = !v.notifications.agents,
            NotifyWorker(WorkerKind::Task) => v.notifications.tasks = !v.notifications.tasks,
            Restore => v.restore_workspace = !v.restore_workspace,
            ContinueInBackground => v.continue_in_background = !v.continue_in_background,
            QuitAll => return self.confirm_quit_all(),
            Motion => v.reduce_motion = !v.reduce_motion,
            WindowAttention => v.window_attention = !v.window_attention,
            CheckVersion(provider) => return self.maintain_provider(provider, None),
            CancelDownload(request) => return self.cancel_npm_download(request),
            ConfirmInstall | ExpandInstall | DismissInstall | SelectInstaller(_) | CheckProvider | ProviderDiagnostics | InstallLog | ClearProgram => return self.installer_setting(s),
            CancelInstall(provider, request) => return self.cancel_install(provider, request),
            InspectHost(provider, index) => {
                if let Some(target) = self.targets.get(index).cloned() {
                    self.settings_route(self::Page::Providers, Route::Provider(provider));
                    self.preferences.environment = Some(target);
                    self.inspect_installers();
                    self.refresh_choices();
                }
                return;
            }
            Catalog => return self.settings_route(self::Page::Providers, Route::Catalog),
            Inspect(provider) => {
                if let Some(Panel::Setup(id)) = self.popup.as_ref().map(|p| &p.kind) {
                    let Some(chat) = self.chats.get(id).filter(|c| c.meta.provider == provider) else { return };
                    let target = chat.meta.root.target.clone();
                    self.show(Panel::Settings, Rect::default());
                    self.start_category(self::Page::Providers);
                    self.preferences.environment = Some(target);
                }
                self.settings_route(self::Page::Providers, Route::Provider(provider));
                self.inspect_installers();
                return;
            }
            Return => {
                self.settings_back();
                return;
            }
            Provider(provider) => return self.toggle_provider(provider),
            Transparent if !state.transparent => return,
            Transparent => v.appearance.transparent = !v.appearance.transparent,
            Blur => {
                v.appearance.blur = !v.appearance.blur;
                v.appearance.blur_strengths = None;
            }
            ResetBlur => {
                v.appearance.blur = false;
                v.appearance.blur_strengths = None;
            }
            Compact => v.appearance.compact = !v.appearance.compact,
            FooterProject => v.footer.project = !v.footer.project,
            FooterTarget => v.footer.target = !v.footer.target,
            FooterWorkers => v.footer.workers = !v.footer.workers,
            FooterModel => v.footer.model = !v.footer.model,
            FooterEffort => v.footer.effort = !v.footer.effort,
            FooterContext => v.footer.context = !v.footer.context,
            FooterPermissions => v.footer.permissions = !v.footer.permissions,
            FooterStatus => v.footer.status = !v.footer.status,
            FooterPet => v.footer.pet = !v.footer.pet,
            Shimmer => v.appearance.shimmer = !v.appearance.shimmer,
            CollapsePrompts => v.appearance.collapse_prompts = !v.appearance.collapse_prompts,
            Recent => {
                v.sidebar.recent = !v.sidebar.recent;
                self.sidebar_dirty = true;
            }
            Icons => v.project_icons = !v.project_icons,
            AlwaysClose => v.always_close = !v.always_close,
            Working => v.working = !v.working,
            Stats => v.git_stats = !v.git_stats,
            Untracked => v.git_untracked = !v.git_untracked,
            ChatCopies => v.chat_copies = !v.chat_copies,
            GitTurns => v.git_turns = !v.git_turns,
            Limits => v.show_limits = !v.show_limits,
            ProcessUsage => v.show_process_usage = !v.show_process_usage,
            KeepAwake => v.keep_awake = !v.keep_awake,
            AutoRefresh => v.auto_refresh = !v.auto_refresh,
            Notes(offset) => {
                state.notes = offset;
                return;
            }
            AutoUpdates if self.updates.managed => return,
            AutoUpdates => {
                v.auto_updates = !v.auto_updates;
                self.schedule_provider_checks();
            }
            ProviderUpdates => {
                v.provider_updates = Some(!v.check_provider_updates());
                self.schedule_provider_checks();
            }
            Update(request) => return self.request_update(request),
            Pick(Select::LimitPolicy, n) => {
                v.limit_policy = match n {
                    1 => LimitPolicy::Automatic,
                    2 => LimitPolicy::Nothing,
                    _ => LimitPolicy::Ask,
                }
            }
            Pick(Select::RefreshInterval, n) => {
                v.auto_refresh = n != 0;
                if let Some(minutes) = n.checked_sub(1).and_then(|i| Settings::REFRESH_INTERVALS.get(i)) {
                    v.refresh_minutes = *minutes;
                }
            }
            Countdown => v.reset_times = !v.reset_times,
            Details(i) => {
                state.detail = (state.detail != Some(i)).then_some(i);
                return;
            }
            Bind(_) | Reset(_) | Defaults => return self.binding_action(s),
        }
        self.refresh_docs = true;
        self.save_settings()
    }
    pub(super) fn adjust_slider(&mut self, k: RangeKind, r: Rect, x: f32) {
        if self.inactive_reason(Setting::Slider(k)).is_some() {
            return;
        }
        let (min, max, _) = k.limits();
        let fraction = ((x - r.x) / r.w.max(1.)).clamp(0., 1.);
        k.change(&mut self.settings, min as f32 + fraction * (max - min) as f32);
        self.refresh_docs |= matches!(k, RangeKind::Text | RangeKind::Width);
    }
    pub(super) fn settings_key(&mut self, k: Key, m: Mods, repeat: bool) -> bool {
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
            return false;
        }
        if self.import_key(k, m, repeat) || self.capture_binding(k, m, repeat) {
            return true;
        }
        if self.preferences.font_search.is_some() {
            return self.font_key(k, m, repeat);
        }
        let lang = self.lang();
        if let Some((kind, selected)) = self.preferences.menu {
            let n = match kind {
                Select::Provider(_) => self.preferences.choices.len(),
                _ => kind.options(lang).len(),
            };
            if n == 0 {
                self.preferences.menu = None;
                return true;
            }
            let server = kind == Select::Provider(FieldKind::OpenCodeServer);
            match k {
                Key::Escape => self.preferences.menu = None,
                Key::Up | Key::Left if server => self.preferences.menu = Some((kind, selected.saturating_sub(1))),
                Key::Down | Key::Right | Key::Tab if server => {
                    let last = self.preferences.choices.iter().rposition(|(_, v)| !matches!(v, Value::NoAction)).unwrap_or_default();
                    self.preferences.menu = Some((kind, (selected + 1).min(last)));
                }
                Key::Up | Key::Left => self.preferences.menu = Some((kind, (selected + n - 1) % n)),
                Key::Down | Key::Right | Key::Tab => self.preferences.menu = Some((kind, (selected + 1) % n)),
                Key::Enter | Key::Space if !repeat => self.setting(Setting::Pick(kind, selected)),
                _ => {}
            }
            return true;
        }
        if k == Key::Enter && self.preferences.query && matches!(self.preferences.route, Route::Catalog) {
            self.refresh_choices();
            if !repeat {
                if let Some(provider) = self.popup.as_ref().and_then(|p| {
                    p.entries.iter().find_map(|i| match i.action {
                        A::Setting(Setting::Inspect(provider)) => Some(provider),
                        _ => None,
                    })
                }) {
                    self.setting(Setting::Inspect(provider));
                }
            }
            return true;
        }
        if m == (Mods { alt: true, ..Mods::NONE }) && matches!(k, Key::Left | Key::Right) {
            if !repeat && self.popup.as_ref().is_some_and(|p| p.editor.preedit.text.is_empty()) {
                self.settings_history(k == Key::Left);
            }
            return true;
        }
        if k == Key::Escape && !matches!(self.preferences.route, Route::Root) && self.settings_back() {
            return true;
        }
        if m.ctrl && matches!(k, Key::PageUp | Key::PageDown) {
            let n = Page::ALL.len();
            self.category(Page::ALL[(self.preferences.page as usize + if k == Key::PageUp { n - 1 } else { 1 }) % n]);
            return true;
        }
        if let Some(p) = self.popup.as_mut() {
            if m.ctrl && k == Key::Char('f') {
                self.preferences.query = true;
                p.editor.select_all();
                return true;
            }
            if k == Key::Escape && !p.editor.draft.text.is_empty() {
                p.editor = Editor::from_draft(Draft::default());
                p.scroll.jump(0.);
                p.selected = 0;
                self.preferences.query = false;
                self.refresh_choices();
                return true;
            }
            if matches!(k, Key::Up | Key::Down | Key::Tab | Key::PageDown | Key::PageUp) {
                self.preferences.query = false;
            }
            if matches!(k, Key::Left | Key::Right) && !self.preferences.query {
                if let Some(A::Setting(Setting::Slider(kind))) = p.entries.get(p.selected).map(|i| &i.action) {
                    let kind = *kind;
                    self.setting(Setting::Step(kind, if k == Key::Left { -1 } else { 1 }));
                    return true;
                }
            }
        }
        false
    }
    pub(super) fn settings_search(&mut self) {
        if self.preferences.font_search.is_some() {
            self.filter_fonts();
            return;
        }
        self.preferences.query = true;
        self.preferences.menu = None;
        self.preferences.keys = shortcuts::Capture::default()
    }
}
