use super::*;
use syntra_core::session::Turn;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Working,
    Compacting,
    Responding,
    Planning,
    Reasoning,
    Operation(OperationKind),
    Sleep,
    Agents,
    Permission,
    Question,
    Stopping,
    StopUnconfirmed,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SidebarOperation {
    block: BlockId,
    stage: Stage,
    detail: Option<Arc<str>>,
    image: bool,
}

fn compact_command(op: &Operation) -> Option<Arc<str>> {
    let source = work::input(op, "", false);
    let shown = syntra_core::command_display::describe(&source);
    let command = shown.command.trim();
    if command.is_empty() || command.len() > 96 || command.contains([';', '|', '&', '>', '<', '$', '\n', '\r', '\'', '"', '`']) {
        return None;
    }
    let mut parts = command.split_whitespace();
    let exe = parts.next()?;
    let subcommand = parts.next()?;
    let prefix = match (exe, subcommand) {
        ("git", "status" | "diff" | "log" | "show" | "branch" | "fetch" | "commit" | "push" | "pull" | "add" | "checkout" | "switch")
        | ("cargo", "build" | "test" | "clippy" | "check" | "fmt" | "run" | "doc" | "bench")
        | ("dotnet", "build" | "test" | "restore" | "publish")
        | ("go", "test" | "build" | "fmt" | "vet")
        | ("npm" | "bun" | "pnpm" | "yarn", "install" | "test" | "build" | "lint" | "start")
        | ("flutter", "test" | "build" | "analyze") => format!("{exe} {subcommand}"),
        ("npm" | "bun" | "pnpm" | "yarn", "run") => {
            let script = parts.next()?;
            if !matches!(script, "build" | "lint" | "test" | "start" | "dev" | "check" | "typecheck") {
                return None;
            }
            format!("{exe} run {script}")
        }
        _ => return None,
    };
    Some(prefix.into())
}

fn compact_detail(op: &Operation, root: &str) -> Option<Arc<str>> {
    use OperationKind::*;
    match op.kind {
        Command => compact_command(op),
        Read | List | Edit | Create | Delete if op.paths.len() == 1 => {
            let path = work::relative(&op.paths[0], root);
            let name = if path.starts_with(['/', '\\']) || path.as_bytes().get(1) == Some(&b':') || path.len() > 64 { path.rsplit(['/', '\\']).next()? } else { path };
            (!name.is_empty() && name.len() <= 96 && !name.contains(char::is_control)).then(|| name.into())
        }
        _ => None,
    }
}

impl SidebarOperation {
    pub(crate) fn updated(previous: Option<Self>, block: &Block, root: &str) -> Option<Self> {
        if previous.as_ref().is_some_and(|p| p.block > block.id) {
            return previous;
        }
        let mut detail = None;
        let mut image = false;
        let stage = match &block.body {
            Body::Assistant { complete: false, .. } => Stage::Responding,
            Body::Assistant { .. } | Body::User { steering: false, .. } => return None,
            Body::Plan { .. } => Stage::Planning,
            Body::Work(group) => {
                if let Some(record) = group.operations.iter().rev().find(|op| !op.operation.background && op.result.status == OperationStatus::Running) {
                    if work::is_sleep(&record.operation) {
                        Stage::Sleep
                    } else if work::waits_for_agents(&record.operation) {
                        Stage::Agents
                    } else {
                        detail = compact_detail(&record.operation, root);
                        image = record.operation.kind == OperationKind::Tool && record.operation.title.rsplit('/').next().is_some_and(|s| matches!(s.trim(), "view_image" | "imageView"));
                        Stage::Operation(record.operation.kind)
                    }
                } else if group.operations.is_empty() && !group.reasoning.is_empty() {
                    Stage::Reasoning
                } else {
                    return None;
                }
            }
            _ => return previous,
        };
        Some(Self { block: block.id, stage, detail, image })
    }

    pub(crate) fn label(&self, russian: bool) -> String {
        if self.image {
            return if russian { "Просматривает изображение" } else { "Viewing an image" }.into();
        }
        use OperationKind::*;
        let Some(detail) = &self.detail else {
            if !russian {
                return self.stage.label(false).into();
            }
            return match self.stage {
                Stage::Responding => "Пишет ответ",
                Stage::Planning => "Обновляет план",
                Stage::Reasoning => "Размышляет",
                Stage::Operation(Command) => "Выполняет команду",
                Stage::Operation(Read) => "Читает файл",
                Stage::Operation(List) => "Просматривает папку",
                Stage::Operation(Search) => "Ищет в файлах",
                Stage::Operation(Edit) => "Вносит изменения",
                Stage::Operation(Create) => "Создаёт файл",
                Stage::Operation(Delete) => "Удаляет файл",
                Stage::Operation(WebSearch) => "Ищет в сети",
                Stage::Operation(WebFetch) => "Загружает страницу",
                Stage::Operation(SpawnAgent) => "Запускает подагента",
                Stage::Operation(AgentMessage) => "Пишет подагенту",
                Stage::Operation(TaskControl) => "Управляет задачами",
                Stage::Operation(Tool) => "Использует инструмент",
                Stage::Agents => "Ожидает подагентов",
                _ => self.stage.label(true),
            }
            .into();
        };
        let (en, ru) = match self.stage {
            Stage::Operation(Command) => ("Running", "Выполняет"),
            Stage::Operation(Read) => ("Reading", "Читает"),
            Stage::Operation(List) => ("Listing", "Просматривает"),
            Stage::Operation(Edit) => ("Editing", "Изменяет"),
            Stage::Operation(Create) => ("Creating", "Создаёт"),
            Stage::Operation(Delete) => ("Deleting", "Удаляет"),
            _ => return self.stage.label(russian).into(),
        };
        format!("{} {detail}", if russian { ru } else { en })
    }

    pub(crate) fn icon(&self) -> Option<icons::Glyph> {
        use icons::Glyph;
        use OperationKind::*;
        if self.image {
            return Some(Glyph::Photograph);
        }
        match self.stage {
            Stage::Operation(Command) => Some(Glyph::Terminal),
            Stage::Operation(Read | List) => Some(Glyph::Document),
            Stage::Operation(Search | WebSearch | WebFetch) => Some(Glyph::Search),
            Stage::Operation(Edit | Create | Delete) => Some(Glyph::Pencil),
            Stage::Operation(SpawnAgent | AgentMessage | TaskControl) | Stage::Agents => Some(Glyph::Agent(0)),
            _ => None,
        }
    }

    pub(crate) fn waiting(&self) -> bool {
        matches!(self.stage, Stage::Agents | Stage::Sleep)
    }
}

impl Stage {
    fn current(doc: &Document, status: &SessionStatus, turn: &Turn, now_ms: i64) -> Self {
        if turn.interrupting {
            return if status.stop_unconfirmed { Self::StopUnconfirmed } else { Self::Stopping };
        }
        if let Some(pending) = status.approvals.iter().find(|p| !p.answered) {
            return if matches!(pending.request.subject, ApprovalSubject::Questions(_)) { Self::Question } else { Self::Permission };
        }
        if status.compacting {
            return Self::Compacting;
        }
        let mut last = Self::Working;
        for i in (0..doc.len()).rev().take(12) {
            let Some(block) = doc.block(BlockId(i as u32)) else { break };
            if block.at_ms < turn.started_ms {
                break;
            }
            match &block.body {
                Body::User { steering: false, .. } => break,
                Body::Assistant { complete: false, .. } => return Self::Responding,
                Body::Assistant { .. } => break,
                Body::Plan { .. } if last == Self::Working => last = Self::Planning,
                Body::Work(group) => {
                    let mut foreground = group.operations.iter().rev().filter(|op| !op.operation.background);
                    if let Some(record) = foreground.clone().find(|op| op.result.status == OperationStatus::Running) {
                        return if work::is_sleep(&record.operation) {
                            Self::Sleep
                        } else if work::waits_for_agents(&record.operation) {
                            Self::Agents
                        } else {
                            Self::Operation(record.operation.kind)
                        };
                    }
                    if last != Self::Working {
                        continue;
                    }
                    if let Some(op) = foreground.next() {
                        let end = op.result.duration_ms.and_then(|ms| i64::try_from(ms).ok()).and_then(|ms| op.started_ms.checked_add(ms));
                        if end.is_some_and(|end| (0..1800).contains(&now_ms.saturating_sub(end))) {
                            last = match op.result.status {
                                OperationStatus::Succeeded => Self::Succeeded,
                                OperationStatus::Denied | OperationStatus::Failed => Self::Failed,
                                OperationStatus::Cancelled => Self::Cancelled,
                                _ => Self::Working,
                            };
                        }
                    } else if !group.reasoning.is_empty() {
                        last = Self::Reasoning;
                    }
                }
                _ => {}
            }
        }
        last
    }

    fn label(self, russian: bool) -> &'static str {
        use OperationKind::*;
        let (en, ru) = match self {
            Self::Working => ("", ""),
            Self::Compacting => ("Compacting context…", "Сжимаю контекст…"),
            Self::Responding => ("Writing a reply", "Пишу ответ"),
            Self::Planning => ("Updating the plan", "Обновляю план"),
            Self::Reasoning => ("Thinking", "Размышляю"),
            Self::Operation(Command) => ("Running a command", "Выполняю команду"),
            Self::Operation(Read) => ("Reading a file", "Читаю файл"),
            Self::Operation(Search) => ("Searching files", "Ищу в файлах"),
            Self::Operation(List) => ("Listing files", "Просматриваю папку"),
            Self::Operation(Edit) => ("Editing files", "Вношу изменения"),
            Self::Operation(Create) => ("Creating a file", "Создаю файл"),
            Self::Operation(Delete) => ("Deleting a file", "Удаляю файл"),
            Self::Operation(WebSearch) => ("Searching the web", "Ищу в сети"),
            Self::Operation(WebFetch) => ("Loading a page", "Загружаю страницу"),
            Self::Operation(SpawnAgent) => ("Starting an agent", "Запускаю агента"),
            Self::Operation(AgentMessage) => ("Messaging an agent", "Пишу агенту"),
            Self::Operation(TaskControl) => ("Managing tasks", "Управляю задачами"),
            Self::Operation(Browser) => ("Using the browser", "Работаю в браузере"),
            Self::Operation(Tool) => ("Using a tool", "Использую инструмент"),
            Self::Sleep => ("Waiting for timer", "Ожидание по таймеру"),
            Self::Agents => ("Waiting for agents", "Жду агентов"),
            Self::Question => ("Waiting for an answer", "Жду ответа"),
            Self::Permission => ("Waiting for approval", "Жду разрешения"),
            Self::StopUnconfirmed => ("Stop unconfirmed", "Остановка не подтверждена"),
            Self::Stopping => ("Stopping", "Останавливаю работу"),
            Self::Succeeded => ("Action completed", "Действие выполнено"),
            Self::Failed => ("Action failed", "Ошибка действия"),
            Self::Cancelled => ("Action cancelled", "Действие отменено"),
        };
        if russian {
            ru
        } else {
            en
        }
    }

    fn color(self, p: crate::theme::Palette) -> Color {
        match self {
            Self::Agents | Self::Permission | Self::Question => p.amber,
            Self::Cancelled | Self::Stopping | Self::StopUnconfirmed => p.neutral,
            Self::Succeeded => p.green,
            Self::Failed => p.secondary,
            _ => p.blue,
        }
    }

    fn immediate(self) -> bool {
        matches!(self, Self::Permission | Self::Question | Self::Stopping | Self::StopUnconfirmed | Self::Sleep | Self::Compacting)
    }
}

pub(super) use crate::duration::elapsed;
use crate::duration::pulse as opacity;

pub(super) struct Progress {
    turn: syntra_core::ids::NativeId,
    start: Instant,
    shown: Stage,
    next: Option<(Stage, Instant)>,
    previous: Option<(Stage, Instant)>,
}

impl Progress {
    fn transition<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, stage: Stage) -> Option<(Stage, f32)> {
        if stage == self.shown {
            self.next = None;
        } else {
            let since = match self.next {
                Some((s, t)) if s == stage => t,
                _ => ui.now,
            };
            let remaining = Duration::from_millis(220).saturating_sub(ui.now.saturating_duration_since(since));
            if remaining.is_zero() || stage.immediate() || self.shown.immediate() {
                let previous = std::mem::replace(&mut self.shown, stage);
                self.previous = Some((previous, ui.now));
                self.next = None;
            } else {
                self.next = Some((stage, since));
                ui.wake_in(remaining);
            }
        }
        let (previous, start) = self.previous?;
        let t = (ui.now.saturating_duration_since(start).as_secs_f32() / 0.16).min(1.);
        if t >= 1. || !ui.animate {
            self.previous = None;
            return None;
        }
        ui.animate();
        Some((previous, t * t * (3. - 2. * t)))
    }
}

impl TranscriptView {
    pub(super) fn working<'a>(&self, status: &'a SessionStatus) -> Option<&'a Turn> {
        status.turn.as_ref().filter(|_| self.state.stream.is_none() && !self.hidden)
    }

    pub(crate) fn paint_progress<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, doc: &Document, status: &SessionStatus) {
        let key = cache::hash((self.id, "working"));
        let clock_key = cache::hash((self.id, "clock"));
        while self.interact.nodes.pop_if(|node| node.id == key || node.id == clock_key).is_some() {}
        let Some(turn) = self.working(status).filter(|_| area.h > 0. && area.w > 0.) else {
            self.progress = None;
            return;
        };
        let column = ui.reading_column(area);
        let height = ui.px(26.).min(area.h);
        let y = area.y + ((self.heights.top(doc.len()) - self.scroll.top) * f64::from(ui.scale)) as f32;
        if y >= area.bottom() || y + height <= area.y {
            self.progress = None;
            return;
        }
        let rect = Rect::new(column.x, y, column.w, height);
        let visible = Rect { h: height.min(area.bottom() - y), ..rect };
        let elapsed_ms = crate::duration::live_ms(ui.now_ms, turn.started_ms);
        let stage = Stage::current(doc, status, turn, ui.now_ms);
        let state = self.progress.get_or_insert_with(|| Progress { turn: turn.id.clone(), start: ui.now, shown: stage, next: None, previous: None });
        if state.turn != turn.id {
            *state = Progress { turn: turn.id.clone(), start: ui.now, shown: stage, next: None, previous: None };
        }
        let previous = state.transition(ui, stage);
        let first = ui.gfx.dl.instances.len();
        let size = ui.px(6.);
        let dot = Rect::new(rect.x, (rect.y + (rect.h - size) / 2.).round(), size, size);
        let active = matches!(state.shown, Stage::Working | Stage::Responding | Stage::Planning | Stage::Reasoning | Stage::Operation(_));
        let alpha = if active && ui.animate && elapsed_ms.is_some() {
            ui.animate();
            opacity(ui.now.saturating_duration_since(state.start))
        } else {
            255
        };
        let color = ui.palette.secondary;
        let mut x = if state.shown == Stage::Sleep {
            rect.x + ui.px(36.)
        } else {
            ui.gfx.dl.circle(dot, state.shown.color(ui.palette).alpha(alpha));
            dot.right() + ui.px(7.)
        };
        let title = if state.shown == Stage::Sleep {
            ui.say("Elapsed this turn", "Весь ход")
        } else if matches!(state.shown, Stage::Agents | Stage::Permission | Stage::Question | Stage::Stopping | Stage::StopUnconfirmed) {
            ui.say("Turn", "Ход")
        } else {
            ui.say("Working", "Работаю")
        };
        let mut text = title.to_owned();
        let mut time = None;
        x += ui.label(Rect::new(x, rect.y, rect.right() - x, rect.h), title, TextRole::Control, color);
        if let Some(ms) = elapsed_ms {
            let clock = elapsed(ms, ui.russian);
            x += ui.label(Rect::new(x, rect.y, rect.right() - x, rect.h), " · ", TextRole::Control, color);
            let width = ui.measure(&clock, TextRole::Code);
            ui.label(Rect::new(x, rect.y, width.ceil() + 1., rect.h), &clock, TextRole::Code, color);
            let bounds = Rect::new(x, rect.y, width.min(rect.right() - x).max(0.), visible.h);
            time = Some(Node::new(clock_key, None, Role::Text, clock, bounds));
            x += width;
            ui.wake_in(Duration::from_millis(1000 - ms % 1000));
        }
        let description = state.shown.label(ui.russian);
        if !description.is_empty() {
            text.push_str(" · ");
            text.push_str(description);
        }
        let room = Rect::new(x, rect.y, rect.right() - x, rect.h);
        let russian = ui.russian;
        let mut paint = |label: &str, alpha: f32| {
            if !label.is_empty() && room.w > ui.px(32.) {
                let line = work::truncate(ui, format!(" · {label}"), room.w);
                ui.label(room, &line, TextRole::Control, color.alpha((255. * alpha).round() as u8));
            }
        };
        if state.shown != Stage::Sleep {
            if let Some((prior, amount)) = previous {
                paint(prior.label(russian), 1. - amount);
                paint(description, amount);
            } else {
                paint(description, 1.);
            }
        }
        ui.gfx.dl.confine(first, visible);
        self.interact.nodes.push(Node::new(key, None, Role::Status, text, visible));
        self.interact.nodes.extend(time);
    }
}
