use crate::doc::{self, TranscriptView};
use crate::editor::{Editor, EditorId};
use crate::effect::*;
use crate::hit::HitMap;
use crate::model::*;
use crate::strings::{Label as L, Lang};
use crate::transcript::TextCommand;
use crate::theme::{DARK, LIGHT};
use crate::ui::{TextRole as Style, Ui};
use syntra_core::command::*;
use syntra_core::document::{Document, Applied};
use syntra_core::event::*;
use syntra_core::ids::*;
use syntra_core::layout::{Area, Axis, Destination, Divider, Layout, MinSize, Point, Side, Solved, Source, Strip, StripGeometry, TabDrag};
use syntra_core::quota::*;
use syntra_core::session::{Activity, Batch, Change, Link, SessionStatus};
use syntra_core::target::{Target, TargetPath};
use syntra_core::transcript::{BlockId, Body, Delivery, Patch};
use syntra_core::workers::{Workers, Indicator};
use syntra_gfx::a11y::{Mark, Node, Role, Tree};
use syntra_gfx::input::*;
use syntra_gfx::render::{Color, Rect};
use syntra_gfx::shell::{WindowCx, FrameInfo, FrameOutcome};
use syntra_gfx::text::{Gfx, TextBackend};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod questions;
mod queue;
mod resend;
mod phone;
mod recovery;
mod transfer;
mod export;
mod statistics;
mod disclosure;
mod update_notice;
mod comparison;
mod fork;
mod turn_usage;
mod import;
mod state;
mod clear;
mod attention;
pub mod notifications;
mod actions;
mod titles;
mod docking;
mod input;
mod autoscroll;
mod suggestions;
mod utility;
mod claude_slash;
mod claude_panel;
mod claude_extra;
mod codex_extra;
mod side;
mod paint;
mod composer;
mod navigation;
mod sidebar;
mod worktrees;
mod diff;
mod shared_folder;
mod palette;
mod workers;
mod preferences;
use preferences::Setting;
mod menus;
mod viewer;
mod edit_menu;
mod confirmation;
mod quota;
mod continuation;
mod process_usage;
mod accounts;
mod sign_in;
mod models;
mod availability;
mod tuning;
mod motion;
mod split_motion;
pub(crate) use motion::Tween;
mod rows;
mod resources;
mod gallery;
#[cfg(test)]
mod tests;

const MIN: MinSize = MinSize { w: 225., h: 220. };
const BODY_LIMIT: usize = 64 << 20;
fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_millis() as i64)
}
fn token() -> u64 {
    WindowId::fresh().0
}
fn native() -> NativeId {
    let a = token();
    let b = token();
    format!("{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}", a >> 32, (a >> 16) & 65535, a & 4095, (b >> 48) & 4095, b & 0xffffffffffff).into()
}
fn rect(a: Area) -> Rect {
    Rect::new(a.x, a.y, a.w, a.h)
}
fn area(r: Rect) -> Area {
    Area { x: r.x, y: r.y, w: r.w, h: r.h }
}
fn overlap(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    Rect::new(x, y, (a.right().min(b.right()) - x).max(0.), (a.bottom().min(b.bottom()) - y).max(0.))
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Region {
    Title,
    Sidebar,
    Tabs,
    Document,
    Composer,
    Menu,
}
#[derive(Clone, PartialEq, Debug)]
enum Holder {
    Field(Field),
    Feed(SessionId),
    Control(Action),
}
#[derive(Clone, PartialEq, Debug)]
enum Typing {
    Field(Field),
    Answer(SessionId),
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Field {
    Composer(SessionId),
    Question(SessionId, BlockId, usize),
    Queue(SessionId, u64),
    AutoCompact(SessionId, u64),
    Side(SessionId),
    Dialog(u64),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PasteTarget {
    Chat(SessionId),
    Question(SessionId),
    Dialog(u64),
}
#[derive(Clone, PartialEq, Debug)]
enum Recipient {
    Composer(SessionId),
    Question(SessionId, BlockId, usize),
    Queue(SessionId, u64),
    AutoCompact(SessionId, u64),
    Side(SessionId, EditorId),
    Dialog(u64, EditorId),
    Answer(SessionId, Scope, (BlockId, usize)),
}
impl Recipient {
    fn paste_target(&self) -> Option<PasteTarget> {
        match *self {
            Self::Composer(id) | Self::Queue(id, _) | Self::Side(id, _) => Some(PasteTarget::Chat(id)),
            Self::Question(id, ..) => Some(PasteTarget::Question(id)),
            Self::Dialog(field, _) => Some(PasteTarget::Dialog(field)),
            Self::Answer(..) | Self::AutoCompact(..) => None,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Selector {
    Composer,
    Project,
    Target,
    Model,
    Effort,
    Permission,
}
#[derive(Clone, PartialEq, Debug)]
enum Choice {
    Login(Option<u64>),
    Workspace(ProjectId, WorkspaceId),
    Projectless,
    Isolated(WorkspaceId, TargetPath),
    Model(ProviderKind, Option<String>),
    Effort(Option<String>),
    Fast(bool),
    ResetModel,
    Permission(PermissionMode),
}
#[derive(Clone, Debug, PartialEq)]
enum Panel {
    QuitAll,
    TableCopy(u64),
    Stats(statistics::Menu),
    MoveChat(SessionId),
    Mute(notifications::ScopeId),
    PaneTools(PaneId),
    Phone,
    Utility(Arc<utility::Dialog>),
    ConfirmedSlash(Arc<claude_slash::Review>),
    ClaudeExtra(SessionId, claude_extra::View),
    Commands(SessionId, suggestions::Listing),
    CodexExtra(SessionId, L),
    Palette,
    ProviderList(Option<SessionId>),
    Shortcuts,
    Setup(SessionId),
    Recover(SessionId),
    Context(SessionId),
    Transfer(SessionId, QuotaScope),
    Export(SessionId),
    Turn(Arc<fork::Review>),
    TurnUsage(SessionId, BlockId, turn_usage::Report),
    Compare(SessionId, QuotaProfile),
    Find(SessionId),
    Settings,
    Changes(TargetPath),
    Worktrees(Arc<worktrees::Browser>),
    Diff(Arc<diff::Review>),
    Working(usize),
    WorkOptions,
    WorkLimit,
    AllWorkers { finished: bool, page: usize },
    SharedFolder(Arc<shared_folder::Review>),
    Chat(SessionId),
    Project(ProjectId),
    ProjectIcons(ProjectId),
    Rename(SessionId),
    RenameProject(ProjectId),
    Accounts(Option<SessionId>),
    Login(QuotaScope),
    RenameLogin(QuotaScope),
    WslProgram(ProviderKind, Target),
    EndUnconfirmed(SessionId, ConnectionId, NativeId),
    Clear(SessionId),
    Delete(SessionId),
    DeleteProject(ProjectId),
    Select(SessionId, Selector),
    FullAccess(SessionId),
    Grant(SessionId, ApprovalId, NativeId),
    FullDefault,
    Workers(SessionId, Option<WorkerKind>),
    Quota,
    ProcessUsage,
    Edit(Field),
    Transcript(SessionId, Scope, Option<BlockId>, Option<crate::transcript::Quote>),
    Resend(SessionId, BlockId, bool),
    Confirm(SessionId, ConnectionId, WorkerKind, Vec<WorkerRun>),
    Link(Target, ResolvedLink),
    Attachments(SessionId),
    Preview(u64, TargetPath, Option<u32>),
    Expanded(u64),
    Approval(SessionId, ApprovalId),
}
#[derive(Clone, Debug, PartialEq)]
enum Action {
    About(preferences::Destination, bool),
    ConfigureProvider(ProviderKind, bool),
    ProcessInfo,
    QuitAll,
    MoveChat(SessionId, ProjectId),
    Unassigned,
    Stats(statistics::Op),
    Mute(notifications::ScopeId, notifications::Period),
    Phone(PhoneRequest),
    PickExport(SessionId),
    CancelExport(u64),
    ProjectModel(SessionId, Arc<ProjectModel>, bool),
    CancelWakeupWait(SessionId, ConnectionId, i64),
    ApplySandbox(SessionId, ConnectionId, bool),
    CreateBranch(u64, u64),
    RunUtility(u64),
    NewCopy(SessionId),
    CancelCopy(u64),
    OpenCopy(TargetPath),
    SelectPrompt(u64, String),
    RunSlash(u64),
    ClaudePanel(SessionId, u64, claude_panel::Op),
    RunRemote(u64),
    Window(HitArea),
    Sidebar,
    Back(bool),
    New(PaneId),
    NewIn(ProjectId, WorkspaceId),
    Reopen,
    EqualiseAll,
    ExpandComposer(SessionId),
    NextAttention,
    Split(Side),
    ZoomPane(PaneId),
    Tab(TabId),
    Close(TabId),
    ScrollTabs(PaneId, i8),
    Focus(PaneId),
    Divider(usize, Axis),
    Resize,
    Open(Panel),
    Dismiss,
    Disabled,
    Archive,
    Expand(ProjectId),
    FoldSection(sidebar::Section),
    Shortcut(sidebar::Section, SessionId),
    Reorder(sidebar::Entry, bool),
    Reveal(SessionId, Option<BlockId>),
    Working(SessionId),
    InspectWorker(SessionId, WorkerRun),
    OpenBeside(SessionId, Side),
    InspectChange(TargetPath, String),
    InspectUntracked(TargetPath, String),
    OpenChangedFile(TargetPath, String),
    Worktree(u64, worktrees::Step),
    Diff(u64, diff::Step),
    ClearFinished,
    FoldWorking,
    SendShared(Arc<shared_folder::Review>),
    Filter(palette::Choice),
    WorkerControl(workers::Op),
    ProjectFolder(TargetPath),
    PeerReview(SessionId, ProviderKind),
    Add(Option<ProjectId>),
    Icon(ProjectId, bool),
    RefreshIcon(ProjectId),
    ChooseIcon(ProjectId, String),
    Pin(SessionId, bool),
    ArchiveChat(SessionId, bool),
    ArchiveProject(ProjectId, bool),
    DeleteProject(ProjectId),
    Clear(SessionId, u64, Option<ConnectionId>, Option<NativeId>),
    KeepContext(SessionId),
    Delete(SessionId),
    Save,
    Pick(SessionId, Choice),
    ApprovalMode(SessionId),
    Grant(SessionId, ApprovalId, NativeId),
    LiveMode(SessionId, ConnectionId, NativeId, PermissionMode),
    Provider(SessionId, ProviderKind),
    Setting(Setting),
    OpenSettings(preferences::Page),
    ManageProviders,
    ConfirmDefaultAccess,
    Connect(Target),
    Check(Target),
    Diagnose(Arc<availability::Review>, availability::Step),
    RunCodex(SessionId, u64),
    RunSeparateReview(SessionId, u64),
    CodexExtra(SessionId, &'static str, String),
    CopyCommand(String),
    Account(accounts::Edit),
    LoginRefresh(QuotaScope),
    Authenticate(Box<QuotaScope>, AuthMethod),
    CancelAuthentication(u64),
    AuthGuide(&'static str),
    ProfileQuota(QuotaScope),
    PinQuota(Option<QuotaPin>),
    Refresh(ProviderKind, Target),
    RefreshGroup(Option<ProviderKind>),
    QuotaReminder(Arc<quota::Reset>, bool),
    LimitChoice(SessionId, NativeId, LimitChoice),
    LimitText(SessionId),
    CheckReset(Arc<quota::Reset>),
    UpdateNotice(String, update_notice::Op),
    Reconnect(SessionId),
    OpenImport(Option<ProjectId>),
    OpenDiscovered,
    Import(import::Choice),
    Recover(SessionId, bool),
    Include(u64, BlockId, u32),
    AddContext(u64, u64),
    Reload(SessionId),
    Queue(SessionId, NativeId, QueueAction),
    QueueHandle(SessionId, NativeId),
    QueueFiles(SessionId, NativeId),
    QueueFold(SessionId),
    QueueUndo(SessionId, NativeId),
    Question(SessionId, BlockId, questions::Op),
    QueueFinish(SessionId, u64, bool),
    ScrollQueue(SessionId, bool),
    Field(Field),
    Complete(u64, usize),
    Prefill(SessionId, String),
    Edit(Field, Key),
    Attach(SessionId),
    Remove(SessionId, usize, u64),
    Side(SessionId, side::Op),
    Submit(SessionId, Option<(ConnectionId, NativeId)>),
    Stop(SessionId, ConnectionId, NativeId),
    StopDeliveryWait(SessionId, ConnectionId, NativeId),
    EndUnconfirmed(SessionId, ConnectionId, NativeId),
    RefreshContext(SessionId, Option<ConnectionId>),
    Stream(SessionId, Option<NativeId>),
    StopVisible(SessionId, ConnectionId, WorkerKind, WorkerRun),
    ReadVisible(SessionId, ConnectionId, WorkerRun),
    StopGroup(SessionId, ConnectionId, WorkerKind, Vec<WorkerRun>),
    Doc(SessionId),
    Transcript(SessionId, Scope, TextCommand),
    Resend(SessionId, BlockId, bool),
    DocumentItem(SessionId, u64),
    Latest(SessionId),
    Answer(SessionId, ApprovalId, String),
    Viewer(u64, viewer::Step),
    Resource(OpenAction),
    Visit,
    CopyLocation,
    CopyLink,
    Inspect(SessionId, usize, u64),
}
#[derive(Clone, Default)]
enum Decor {
    #[default]
    Plain,
    Header(String),
    Usage(ProviderKind, String),
    Meter {
        window: String,
        reading: Reading,
        reset: String,
    },
    InstallRadio,
    ProviderStatus(bool),
    InstallCommand,
    InstallLog,
    Footnote,
    Secondary,
    Worker {
        state: WorkerStatus,
        started: Option<i64>,
        ended: Option<i64>,
    },
    Stop,
    Heading,
    Diagnostic,
    Metric,
    Process(Resources),
    Command,
    DiffLine,
    Change {
        additions: u64,
        deletions: u64,
        binary: bool,
        status: String,
    },
}
#[derive(Clone)]
struct Item {
    name: String,
    action: Action,
    detail: String,
    tip: bool,
    value: Option<String>,
    indent: usize,
    checked: Option<bool>,
    decor: Decor,
}
impl Item {
    fn new(name: impl Into<String>, action: Action) -> Self {
        Self { name: name.into(), action, detail: String::new(), tip: false, value: None, indent: 0, checked: None, decor: Decor::Plain }
    }
    fn decor(mut self, decor: Decor) -> Self {
        self.decor = decor;
        self
    }
    fn value(mut self, value: &str) -> Self {
        self.value = Some(value.into());
        self
    }
    fn tip(mut self, help: impl Into<String>) -> Self {
        self.tip = true;
        self.help(help)
    }
    fn help(mut self, help: impl Into<String>) -> Self {
        self.detail = help.into();
        self
    }
}
struct Popup {
    provider_text: availability::ProviderText,
    process_info: process_usage::Info,
    link_parent: Option<Box<Popup>>,
    preview_image: bool,
    link_text: Option<String>,
    viewer: Option<Box<viewer::Viewer>>,
    icon_choices: Option<Vec<(IconInfo, resources::ProjectIcon)>>,
    readable: bool,
    arrowed: Option<u64>,
    kind: Panel,
    anchor: Rect,
    field: u64,
    context: Option<recovery::Review>,
    filters: palette::Filters,
    editor: Editor,
    entries: Vec<Item>,
    selected: usize,
    scroll: f32,
    reveal: bool,
    shown: Option<usize>,
    drawn: Range<usize>,
    fixed_rows: usize,
    follow_check: bool,
    workers_changed: bool,
    worker_list: workers::List,
    provider_scroll: HashMap<ProviderKind, f32>,
}
impl Popup {
    fn note_drawn(drawn: &mut Range<usize>, row: usize) {
        *drawn = if drawn.start == drawn.end { row } else { drawn.start }..row + 1;
    }
    fn row_to_show(&mut self) -> Option<usize> {
        let selected = std::mem::take(&mut self.reveal).then_some(self.selected);
        self.shown.take().or(selected)
    }
    fn editable(&self) -> bool {
        self.worker_list.editing()
            || matches!(&self.kind, Panel::Stats(m) if m.editable())
            || self.viewer.as_ref().is_some_and(|v| v.find)
            || matches!(&self.kind,Panel::Turn(r) if r.editable())
            || matches!(&self.kind,Panel::Utility(d) if d.input)
            || matches!(self.kind, Panel::Context(_) | Panel::Transfer(..) | Panel::Settings | Panel::Palette | Panel::ProviderList(_) | Panel::Find(_) | Panel::Rename(_) | Panel::RenameProject(_) | Panel::RenameLogin(_) | Panel::WslProgram(..))
    }
}
enum Request {
    Program(ProviderKind, Target),
    Stats(syntra_core::statistics::Dataset),
    Export(ExportChat),
    Clipboard(Recipient),
    Files(SessionId),
    LocateImage(SessionId, NativeId),
    Folder(Option<ProjectId>, Option<SessionId>),
    Icon(ProjectId),
}
struct Drag {
    tab: TabDrag,
    origin: Action,
    moving: bool,
    dest: Option<Destination>,
    pair: Option<syntra_core::layout::PairTarget>,
    needs_frame: bool,
    unavailable: bool,
    preview: Option<Area>,
    line: Option<Tween>,
    last_frame: Option<Instant>,
}
struct DividerDrag {
    divider: Divider,
    start: Point,
    initial: Layout,
    animation_frame: Option<Layout>,
    last: Layout,
}
enum Capture {
    Confirm(u64, Box<Action>),
    WorkerStop(u64, Box<Action>),
    Queue(SessionId, NativeId),
    OverlayButton(Box<Action>),
    ChoiceScroll(f32),
    Scroll { owner: Option<u64>, start: f32, offset: f32, ratio: f32 },
    SideResize(SessionId),
    SideDoc(SessionId),
    Drag(Box<Drag>),
    Slider(preferences::RangeKind, Rect),
    Effort(SessionId),
    Resize { width: f32, open: bool },
    Divider(Box<DividerDrag>),
    Text(Field),
    Doc(SessionId),
}
#[derive(Default)]
struct Rail {
    motion: motion::StripMotion,
    offset: f32,
    max: f32,
    shown: Option<TabId>,
    tabs: Vec<Area>,
    strip: Area,
    body: Area,
}
#[derive(Default)]
struct Surface {
    worker_space: HashMap<SessionId, Rect>,
    worker_motion: workers::Motion,
    disclosures: disclosure::Transitions,
    feedback: motion::Feedback,
    hits: HitMap<usize>,
    actions: Vec<(u64, Action, Region)>,
    tree: Tree,
    node_names: Vec<String>,
    composer_paints: Vec<(SessionId, u64, Range<usize>)>,
    repeated_names: HashMap<u64, u32>,
    composer_layout: Option<syntra_gfx::paragraph::TextLayout>,
    composer_metrics: Option<crate::editor::Metrics>,
    parent: u64,
    region: Option<Region>,
    pane_clip: Option<Rect>,
    hit_clip: Option<Rect>,
    clip: Option<Rect>,
}
impl Surface {
    fn at(&self, x: f32, y: f32) -> Option<(Action, Rect, CursorIcon)> {
        let hit = self.hits.at(x, y)?;
        Some((self.actions.get(hit.action)?.1.clone(), hit.area, hit.cursor))
    }
    fn beneath_menu(&self, x: f32, y: f32) -> Option<(Action, Rect, CursorIcon)> {
        let hits = self.hits.iter().filter(|hit| hit.area.contains(x, y));
        let (hit, action) = hits.filter_map(|hit| self.actions.get(hit.action).filter(|(_, _, region)| *region != Region::Menu).map(|(_, action, _)| (hit, action))).max_by_key(|(hit, _)| hit.layer)?;
        Some((action.clone(), hit.area, hit.cursor))
    }
}
struct Stream {
    latest: composer::Latest,
    draw: Vec<syntra_gfx::render::Instance>,
    leaves: Vec<doc::LeafPage>,
    document: Document,
    view: TranscriptView,
    through: u64,
    history_request: Option<(ConnectionId, u32, WorkerStatus)>,
    visible: Range<u32>,
    bounds: Rect,
    shift: f32,
    loading: bool,
}
impl Stream {
    fn new(id: SessionId, state: ViewState, loading: bool) -> Self {
        Self { latest: Default::default(), draw: Vec::new(), leaves: vec![], view: TranscriptView::new(id, state), document: Document::default(), through: 0, history_request: None, visible: 0..0, bounds: Rect::default(), shift: 0., loading }
    }
}
struct Chat {
    clearing: Option<Box<Chat>>,
    clear_failed: bool,
    meta: SessionMeta,
    persisted: bool,
    inherited_access: bool,
    inherited_model: bool,
    chosen_model: bool,
    saving_settings: usize,
    save_failed: bool,
    started: bool,
    opened: bool,
    history_failed: bool,
    revision: u64,
    blocks: u32,
    status: SessionStatus,
    operation: Option<crate::transcript::SidebarOperation>,
    provisional: bool,
    title_excerpt: Option<String>,
    title_request: Option<(u64, ConnectionId)>,
    last_duration: Option<u64>,
    limit_phase: Option<LimitPhase>,
    work_result: Option<syntra_core::records::WorkResult>,
    interrupted: bool,
    completed_turn: Option<(NativeId, u32)>,
    close_through: Option<u64>,
    turn_git: Option<std::sync::Weak<syntra_core::git::GitStats>>,
    notice: attention::Notice,
    alerts: notifications::Progress,
    command_result: Option<suggestions::CodexResult>,
    remote_command: Option<claude_extra::RemoteResult>,
    vim_normal: bool,
    commands_closed: bool,
    effort_before_persistent: Option<(String, String)>,
    commands: Option<(ConnectionId, Vec<String>)>,
    command_revision: u64,
    workers: Workers,
    editor: Editor,
    footer_mode: composer::FooterMode,
    composer_expansion: motion::Tween,
    wait_since: Option<Instant>,
    pending_workspace: Option<WorkspaceId>,
    prompt_suggestion: Option<composer::PromptSuggestion>,
    held_prompt: Option<(u64, ConnectionId, NativeId, String)>,
    scope: Scope,
    next_child: Option<NativeId>,
    streams: HashMap<Scope, Stream>,
    questions: questions::Panel,
    saved: ViewState,
    parent_view: Option<ViewState>,
    waiting: VecDeque<Batch>,
    weight: usize,
    answered: HashSet<ApprovalId>,
    interrupt: Option<(ConnectionId, NativeId)>,
    grant_after_ack: Option<(ApprovalId, NativeId)>,
    changing_mode: Option<(ConnectionId, u64, PermissionMode)>,
    fork_revision: Option<u64>,
    pending: Option<Submission>,
    pending_reply: Option<NativeId>,
    outbox: queue::PanelState,
    limit_text: continuation::CardText,
    attaching: usize,
    strip: composer::Strip,
    queued: Option<(NativeId, u64)>,
    sent_prompt: Option<NativeId>,
}
impl Chat {
    fn current(&self) -> Option<&Stream> {
        self.streams.get(&self.scope)
    }
    fn current_mut(&mut self) -> Option<&mut Stream> {
        self.streams.get_mut(&self.scope)
    }
    fn title(&self, l: Lang) -> std::borrow::Cow<'_, str> {
        if self.meta.title.trim().is_empty() {
            l.t(L::New).into()
        } else {
            l.pick(&self.meta.title)
        }
    }
    fn live(&self) -> Option<(ConnectionId, NativeId)> {
        Some((self.status.connection?, self.status.turn.as_ref()?.id.clone()))
    }
    fn delivery_wait(&self) -> Option<(ConnectionId, NativeId)> {
        if self.meta.provider != ProviderKind::Claude || self.scope != Scope::Foreground || self.clearing.is_some() || self.status.link != Link::Ready || self.status.turn.is_some() {
            return None;
        }
        Some((self.status.connection?, self.sent_prompt.clone()?))
    }
    fn grant_option(&self, id: ApprovalId, turn: &NativeId) -> Option<String> {
        if self.status.connection != Some(id.connection)
            || self.status.link != Link::Ready
            || !self.meta.provider.supports_permission(PermissionMode::Full)
            || self.changing_mode.is_some()
            || self.interrupt.is_some()
            || self.answered.contains(&id)
            || !self.status.turn.as_ref().is_some_and(|t| t.id == *turn && !t.interrupting)
        {
            return None;
        }
        let approval = self.status.approvals.iter().find(|a| a.request.id == id && !a.answered && a.worker.is_none() && matches!(a.request.subject, ApprovalSubject::Command { .. } | ApprovalSubject::Tool { .. } | ApprovalSubject::Edit { .. }))?;
        let mut options = approval.request.options.iter().filter(|o| o.kind == ApprovalChoice::AllowOnce && o.detail.is_none());
        let option = options.next()?;
        options.next().is_none().then(|| option.id.clone())
    }
    fn can_steer(&self) -> bool {
        self.status.link == Link::Ready && self.status.ready.as_ref().is_some_and(|r| r.capabilities.steer) && self.status.approvals.is_empty() && self.interrupt.is_none() && self.status.turn.as_ref().is_some_and(|t| !t.interrupting)
    }
}
struct PendingFolder {
    project: Option<ProjectId>,
    session: Option<SessionId>,
    root: TargetPath,
    deadline: Instant,
}
struct PendingDeletion {
    chat: Chat,
    restore_if_active: Option<TabId>,
}
pub struct App {
    stats: statistics::Dashboard,
    russian_system: bool,
    dictation: Option<(u64, SessionId, u64)>,
    dark: bool,
    motion: bool,
    splits: split_motion::SplitMotion,
    transitions: motion::Transitions,
    settings: Settings,
    updates: syntra_core::update::Status,
    update_notice: update_notice::Notice,
    restore_after_update: bool,
    layout: Layout,
    zoomed: Option<PaneId>,
    solved: Solved,
    space: Area,
    scale: f32,
    size: Rect,
    projects: Vec<Project>,
    chats: HashMap<SessionId, Chat>,
    deleting: HashMap<SessionId, PendingDeletion>,
    previous: Option<(SessionId, u64, Document)>,
    fresh: HashMap<TabId, SessionId>,
    sidebar_rows: Vec<sidebar::Row>,
    placement: sidebar::Placement,
    sidebar_dirty: bool,
    navigation: navigation::Navigation,
    diff_quotes: VecDeque<diff::Anchor>,
    importing: import::State,
    discovered: import::Discovered,
    preferences: preferences::State,
    history_backups: Vec<syntra_core::records::HistoryBackup>,
    attention: attention::Window,
    desktop: notifications::Inbox,
    hosts: HashMap<Target, HostStatus>,
    targets: Vec<Target>,
    maintenance: preferences::Applications,
    sign_in: sign_in::State,
    installation: HashMap<(ProviderKind, Target), Option<Instant>>,
    setup: HashMap<(ProviderKind, Target, Option<u64>), ProviderSetup>,
    availability: availability::State,
    quota: QuotaCache,
    limits_bar: Option<quota::Toolbar>,
    process_usage: Option<ProcessUsage>,
    checks: HashMap<QuotaScope, quota::Check>,
    usage_batch: Option<quota::Progress>,
    resets: quota::Reminders,
    phone: PhoneStatus,
    exporting: Option<(SessionId, u64, u64)>,
    peer_review: Option<(SessionId, QuotaScope, u64)>,
    zone: crate::zone::Zone,
    icons: HashMap<ProjectId, resources::ProjectIcon>,
    icon_info: HashMap<ProjectId, IconInfo>,
    icon_drop: Option<ProjectId>,
    released_textures: Vec<u64>,
    icon_requests: HashSet<ProjectId>,
    icon_previews: Vec<u64>,
    layout_budget: doc::LayoutBudget,
    refresh_docs: bool,
    doc_nodes: HashMap<u64, SessionId>,
    gallery: gallery::Gallery,
    image_info: Vec<doc::ImageInfo>,
    image_files: resources::ImageFiles,
    images: Vec<(u64, DecodedImage)>,
    pending_link: Option<(Instant, input::PendingLink)>,
    link_source: Option<(SessionId, Scope, u64)>,
    link_heading: Option<String>,
    copy_source: Option<(SessionId, Scope, u64)>,
    copy_anchor: Option<Rect>,
    copied: Option<(Rect, Instant)>,
    resend: resend::State,
    thumbnails: HashMap<TargetPath, u64>,
    attachment_preview: composer::Preview,
    copy: Option<u64>,
    clipboard: Option<Arc<str>>,
    history: Vec<HistoryHit>,
    found: Vec<BlockId>,
    past: VecDeque<TabId>,
    future: Vec<TabId>,
    surface: Surface,
    focus: Region,
    focused: Option<Action>,
    focus_node: Option<u64>,
    popup: Option<Popup>,
    parked: HashMap<(SessionId, Scope), side::Thread>,
    utilities: utility::State,
    sides: HashMap<SessionId, side::Thread>,
    suggestions: Option<suggestions::Suggestions>,
    composing: Option<Option<Recipient>>,
    composition_home: Option<Option<Recipient>>,
    composition_left: bool,
    edit_menu: Option<edit_menu::EditMenu>,
    prepare_composer: bool,
    prepared_codex: Option<(Target, Instant)>,
    pointer: Option<(f32, f32)>,
    capture: Option<Capture>,
    autoscroll: Option<autoscroll::AutoScroll>,
    reset_scroll_cursor: bool,
    spent_key: Option<Key>,
    held_after_failed_paste: bool,
    failed_pastes: Vec<Recipient>,
    effort_motion: tuning::EffortMotion,
    hover: Option<Action>,
    hover_id: Option<u64>,
    hover_since: Instant,
    rails: HashMap<PaneId, Rail>,
    side_scroll: f32,
    side_max: f32,
    overlay: bool,
    crowded: bool,
    drawer: bool,
    return_composer: Option<SessionId>,
    tabbed: bool,
    archive: bool,
    drop: Option<SessionId>,
    drop_fade: Option<(SessionId, motion::Tween)>,
    requests: HashMap<u64, Request>,
    discovery: Option<Instant>,
    waiting_folders: Vec<(Option<ProjectId>, Option<SessionId>, String)>,
    folders: VecDeque<PendingFolder>,
    toast: Option<(String, Instant)>,
    failures: VecDeque<(Option<SessionId>, String, Instant)>,
    waiting_attachments: Vec<(SessionId, Option<Effect>)>,
    choosing_files: Option<SessionId>,
    held: Option<String>,
    effects: Vec<Effect>,
    queue: VecDeque<Update>,
    queued_bytes: usize,
    closing: bool,
    done: bool,
    quit: bool,
}
impl App {
    pub fn new(russian_system: bool) -> Self {
        debug_assert!(crate::strings::ALL.iter().all(|&key| !Lang(russian_system).t(key).is_empty()));
        let mut app = Self {
            russian_system,
            dictation: None,
            dark: true,
            motion: true,
            splits: Default::default(),
            transitions: Default::default(),
            settings: Settings::default(),
            updates: syntra_core::update::Status::default(),
            update_notice: update_notice::Notice::default(),
            restore_after_update: false,
            layout: Layout::new(),
            zoomed: None,
            solved: Solved::default(),
            space: Area::default(),
            scale: 1.,
            size: Rect::default(),
            projects: vec![],
            chats: HashMap::new(),
            deleting: HashMap::new(),
            previous: None,
            fresh: HashMap::new(),
            sidebar_rows: vec![],
            placement: Default::default(),
            sidebar_dirty: true,
            navigation: navigation::Navigation::default(),
            diff_quotes: VecDeque::new(),
            importing: import::State::default(),
            discovered: import::Discovered::default(),
            preferences: preferences::State::default(),
            history_backups: Vec::new(),
            stats: Default::default(),
            attention: attention::Window::default(),
            desktop: Default::default(),
            hosts: HashMap::new(),
            targets: vec![Target::Local],
            maintenance: preferences::Applications::default(),
            sign_in: sign_in::State::default(),
            installation: Default::default(),
            setup: HashMap::new(),
            availability: availability::State::default(),
            quota: QuotaCache::default(),
            process_usage: None,
            limits_bar: None,
            checks: HashMap::new(),
            usage_batch: None,
            resets: quota::Reminders::default(),
            phone: PhoneStatus::Off,
            exporting: None,
            peer_review: None,
            zone: Default::default(),
            icons: HashMap::new(),
            icon_info: HashMap::new(),
            icon_drop: None,
            released_textures: Vec::new(),
            icon_requests: HashSet::new(),
            icon_previews: Vec::new(),
            layout_budget: doc::LayoutBudget::default(),
            refresh_docs: true,
            doc_nodes: HashMap::new(),
            gallery: gallery::Gallery::default(),
            image_info: vec![],
            image_files: Default::default(),
            images: vec![],
            pending_link: None,
            link_source: None,
            link_heading: None,
            copy_source: None,
            copy_anchor: None,
            copied: None,
            resend: resend::State::default(),
            thumbnails: HashMap::new(),
            attachment_preview: Default::default(),
            copy: None,
            clipboard: None,
            history: vec![],
            found: vec![],
            past: VecDeque::new(),
            future: vec![],
            surface: Surface::default(),
            focus: Region::Composer,
            focused: None,
            focus_node: None,
            popup: None,
            parked: HashMap::new(),
            utilities: utility::State::default(),
            sides: HashMap::new(),
            suggestions: None,
            composing: None,
            composition_home: None,
            composition_left: false,
            edit_menu: None,
            prepare_composer: false,
            prepared_codex: None,
            pointer: None,
            capture: None,
            autoscroll: None,
            reset_scroll_cursor: false,
            spent_key: None,
            held_after_failed_paste: false,
            failed_pastes: Vec::new(),
            effort_motion: Default::default(),
            hover: None,
            hover_id: None,
            hover_since: Instant::now(),
            rails: HashMap::new(),
            side_scroll: 0.,
            side_max: 0.,
            overlay: false,
            crowded: false,
            drawer: false,
            return_composer: None,
            tabbed: false,
            archive: false,
            drop: None,
            drop_fade: None,
            requests: HashMap::new(),
            discovery: cfg!(windows).then(|| Instant::now() + Duration::from_secs(30)),
            waiting_folders: vec![],
            folders: VecDeque::new(),
            toast: None,
            failures: VecDeque::new(),
            waiting_attachments: Vec::new(),
            choosing_files: None,
            held: None,
            effects: vec![],
            queue: VecDeque::new(),
            queued_bytes: 0,
            closing: false,
            done: false,
            quit: false,
        };
        app.ensure_tabs();
        app
    }
    fn lang(&self) -> Lang {
        Lang(self.settings.language.russian(self.russian_system))
    }
    fn active(&self) -> Option<TabId> {
        self.layout.pane(self.layout.focused()).ok()?.active
    }
    fn session(&self, tab: TabId) -> Option<SessionId> {
        self.layout.tab(tab).ok()?.session.or_else(|| self.fresh.get(&tab).copied())
    }
    fn current(&self) -> Option<SessionId> {
        self.session(self.active()?)
    }
    fn error(&mut self, message: impl Into<String>) {
        let message = message.into();
        let message = match self.lang().pick(&message) {
            std::borrow::Cow::Owned(text) => text,
            std::borrow::Cow::Borrowed(_) => message,
        };
        let seconds = if message.chars().nth(90).is_some() { 10 } else { 6 };
        self.toast = Some((message, Instant::now() + Duration::from_secs(seconds)))
    }
    fn session_error(&mut self, session: Option<SessionId>, message: String) {
        let l = self.lang();
        let background = session.filter(|&id| self.current() != Some(id)).and_then(|id| self.chats.get(&id));
        let message = match background {
            Some(c) => {
                let title = l.pick(&c.meta.title);
                let title = if title.trim().is_empty() { l.t(L::New).to_owned() } else { title.chars().take(60).collect() };
                format!("{title}: {}", l.pick(&message))
            }
            None => message,
        };
        self.error(message);
        if let Some((message, until)) = self.toast.clone() {
            self.failures.retain(|(id, text, _)| *id != session || *text != message);
            if self.failures.len() >= 3 {
                self.failures.pop_front();
            }
            self.failures.push_back((session, message, until));
        }
    }
    pub fn hold(&mut self, message: Option<String>) {
        self.held = message
    }
    pub fn take_effects(&mut self) -> Vec<Effect> {
        if std::mem::take(&mut self.prepare_composer) && !self.closing {
            self.prepare_current_composer();
        }
        std::mem::take(&mut self.effects)
    }
    pub fn accessibility(&mut self) -> Option<Tree> {
        Some(self.surface.tree.clone())
    }
    pub fn accessibility_if_changed(&self, previous: &Tree) -> Option<Tree> {
        (&self.surface.tree != previous).then(|| self.surface.tree.clone())
    }
    pub fn draft_session_ids(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.chats.iter().filter_map(|(&id, chat)| {
            let draft = &chat.editor.draft;
            (!draft.text.is_empty() || !draft.attachments.is_empty() || chat.pending.is_some() || chat.attaching > 0).then_some(id)
        })
    }

    pub fn visible_session_ids(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.solved.panes.iter().filter_map(|&(pane, _)| self.session(self.layout.pane(pane).ok()?.active?))
    }
    pub fn visible_sessions(&self) -> std::collections::HashSet<SessionId> {
        self.visible_session_ids().collect()
    }
    pub fn has_history(&self, id: SessionId) -> bool {
        self.chats.get(&id).is_some_and(|chat| chat.blocks > 0)
    }
    pub fn set_zone(&mut self, zone: crate::zone::Zone) {
        self.zone = zone;
    }
    pub fn should_hide(&self) -> bool {
        self.closing
    }
    pub fn shutdown_complete(&self) -> bool {
        self.done
    }
    pub fn flush_window(&mut self, cx: &mut dyn WindowCx) {
        self.validate_autoscroll(!self.attention.background());
        if std::mem::take(&mut self.reset_scroll_cursor) {
            cx.capture_pointer(false);
            cx.set_cursor(CursorIcon::Default);
            cx.request_frame();
        }
        if !self.closing {
            self.attention.flush(self.settings.window_attention, cx);
        }
        self.settle_attachments(cx);
        if self.done && !self.quit {
            self.quit = true;
            cx.quit()
        }
        if let Some(text) = self.clipboard.take() {
            let anchor = self.copy_anchor.take();
            if cx.set_clipboard_text(&text) {
                self.copied = anchor.map(|rect| (rect, Instant::now()));
                cx.announce(self.lang().t(L::Copied), false);
                cx.request_frame()
            } else {
                self.copied = None;
                self.error(self.lang().t(L::Clipboard))
            }
        }
    }
}
