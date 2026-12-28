use super::*;
use std::borrow::Cow;

#[derive(Clone, Copy)]
enum Icon {
    Folder(Option<resources::ProjectIcon>),
    Desktop,
    Terminal,
    Model(ProviderKind),
    Context(Option<f32>),
    Work(bool, bool, bool),
    Shield(bool),
    More(bool),
}

fn draw_icon<B: TextBackend>(ui: &mut Ui<'_, B>, icon: Icon, x: f32, y: f32, color: Color) {
    let k = ui.scale;
    let dl = &mut ui.gfx.dl;
    let rect = |a, b, w, h| Rect::new(x + a * k, y + b * k, w * k, h * k);
    let pt = |(a, b): (f32, f32)| (x + a * k, y + b * k);
    let stroke = 1.3 * k;
    match icon {
        Icon::Folder(image) => {
            if image.is_some_and(|icon| icon.draw(ui, rect(-8., -8., 16., 16.))) {
                return;
            }
            let dl = &mut ui.gfx.dl;
            dl.polyline(&[(-6.5, 4.), (-6.5, -4.5), (-5.5, -5.5), (-2., -5.5), (0., -3.5), (5.5, -3.5), (6.5, -2.5), (6.5, 4.), (5.5, 5.), (-5.5, 5.), (-6.5, 4.)].map(pt), stroke, color);
            dl.rect(rect(-6., -1.6, 12., 1.1), color);
        }
        Icon::Desktop => {
            dl.outline(rect(-7., -6., 14., 10.5), color, 2. * k, stroke);
            dl.rect(rect(-0.75, 4., 1.5, 2.), color);
            dl.round_rect(rect(-3.5, 5.5, 7., 1.35), color, k * 0.6)
        }
        Icon::Terminal | Icon::Model(ProviderKind::Codex) => {
            if matches!(icon, Icon::Terminal) {
                dl.outline(rect(-7.5, -6., 15., 12.), color, 2. * k, stroke);
            } else {
                dl.polyline(&[(0., -7.), (6.5, -3.5), (6.5, 3.5), (0., 7.), (-6.5, 3.5), (-6.5, -3.5), (0., -7.)].map(pt), stroke, color)
            }
            dl.chevron((x - 2. * k, y), 4.5 * k, 0., stroke, color);
            dl.rect(rect(0., 1.5, 3.5, 1.25), color)
        }
        Icon::Model(ProviderKind::Acp(_)) => {
            dl.polyline(&[(-3., -4.), (-7., 0.), (-3., 4.)].map(pt), stroke, color);
            dl.polyline(&[(3., -4.), (7., 0.), (3., 4.)].map(pt), stroke, color);
            dl.polyline(&[(1.5, -6.), (-1.5, 6.)].map(pt), stroke, color);
        }
        Icon::Model(ProviderKind::Claude) => {
            for i in 0..6 {
                let (s, c) = (i as f32 * std::f32::consts::FRAC_PI_6 + 0.17).sin_cos();
                dl.polyline(&[(-6.5 * c, -6.5 * s), (6.5 * c, 6.5 * s)].map(pt), 1.75 * k, color)
            }
        }
        Icon::Context(fraction) => {
            dl.ring(rect(-6.5, -6.5, 13., 13.), ui.palette.decoration, stroke);
            if let Some(fraction) = fraction {
                if fraction > 0. {
                    let arc: [_; 25] = std::array::from_fn(|i| {
                        let (s, c) = (std::f32::consts::TAU * fraction * i as f32 / 24.).sin_cos();
                        pt((5.85 * s, -5.85 * c))
                    });
                    dl.polyline(
                        &arc,
                        2. * k,
                        if fraction <= 0.05 {
                            ui.palette.red
                        } else if fraction <= 0.2 {
                            ui.palette.amber
                        } else {
                            color
                        },
                    );
                }
            } else {
                dl.round_rect(rect(-3., -0.75, 6., 1.5), color, k * 0.6);
            }
        }
        Icon::Work(active, _, _) => {
            let dot = rect(-3.5, -3.5, 7., 7.);
            if active {
                dl.circle(dot, color)
            } else {
                dl.ring(dot, color, stroke)
            }
        }
        Icon::More(_) => {
            for dx in [-5., 0., 5.] {
                dl.circle(rect(dx - 1.3, -1.3, 2.6, 2.6), color)
            }
        }
        Icon::Shield(_) => {
            dl.polyline(&[(0., -6.5), (5.5, -4.5), (5.5, 0.), (4., 3.5), (0., 6.5), (-4., 3.5), (-5.5, 0.), (-5.5, -4.5), (0., -6.5)].map(pt), stroke, color);
            dl.polyline(&[(-2.2, -0.5), (-0.6, 1.3), (2.5, -2.)].map(pt), stroke, color)
        }
    }
}

pub(in super::super) fn provider<B: TextBackend>(ui: &mut Ui<'_, B>, kind: ProviderKind, x: f32, y: f32) {
    let p = ui.palette;
    draw_icon(ui, Icon::Model(kind), x, y, if kind == ProviderKind::Claude { p.accent } else { p.text })
}

struct Control<'a> {
    icon: Option<Icon>,
    label: Cow<'a, str>,
    name: String,
    action: Action,
    help: Option<String>,
    width: f32,
}

impl Control<'_> {
    fn context(id: SessionId, l: Lang, usage: Option<ContextUsage>) -> Self {
        let remaining = usage.and_then(ContextUsage::remaining);
        let format_percent = |value: f64| {
            let percent = format!("{value:.1}");
            let digits = percent.trim_end_matches(".0");
            if l.0 {
                format!("{}%", digits.replace('.', ","))
            } else {
                format!("{digits}%")
            }
        };
        let compact = remaining.map_or_else(|| "—".into(), |(_, percent)| format_percent(percent));
        let label = match (remaining, usage) {
            (Some(_), _) if l.0 => format!("Свободно {compact}"),
            (Some(_), _) => format!("{compact} free"),
            (_, Some(usage)) if l.0 => format!("Контекст · {}", usage.used_tokens),
            (_, Some(usage)) => format!("Context · {}", usage.used_tokens),
            _ => l.t(L::NoData).into(),
        };
        let name = format!("{} · {label}", l.t(L::SlashTokens));
        let icon = Some(Icon::Context(remaining.map(|(_, percent)| (percent / 100.) as f32)));
        let help = if let (Some((_, free)), Some(ContextUsage { used_tokens, window_tokens: Some(total) })) = (remaining, usage) {
            let used = format_percent(100. - free);
            let grouped = |value: u64| {
                let mut out = String::new();
                let digits = value.to_string();
                for (i, c) in digits.chars().enumerate() {
                    if i > 0 && (digits.len() - i).is_multiple_of(3) {
                        out.push(' ');
                    }
                    out.push(c);
                }
                out
            };
            let counts = format!("{} / {}", grouped(used_tokens), grouped(total));
            if l.0 {
                format!(
                    "Контекст
Использовано {used} · {label}
{counts} токенов"
                )
            } else {
                format!(
                    "Context window
{used} used · {label}
{counts} tokens"
                )
            }
        } else {
            name.clone()
        };
        Self { icon, label: compact.into(), name, action: suggestions::Report::Context.open(id), help: Some(help), width: 0. }
    }

    fn badge(&self) -> bool {
        matches!(self.icon, Some(Icon::Work(_, _, true)))
    }

    fn chevron(&self) -> bool {
        !self.badge() && self.icon.is_some() && !self.label.is_empty() && matches!(self.action, Action::Open(Panel::Select(..) | Panel::Workers(..)))
    }

    fn measure<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let pad =
            12. + if self.badge() {
                12.
            } else if self.icon.is_some() {
                20.
            } else {
                0.
            } + if self.chevron() { 13. } else { 0. };
        self.width = (ui.measure(&self.label, Style::Control).ceil() + pad * ui.scale).max(26. * ui.scale)
    }

    fn icon_only(&mut self, k: f32) {
        self.width = 26. * k;
        self.label = Cow::Borrowed("");
    }

    fn draw<B: TextBackend>(self, ui: &mut Ui<'_, B>, surface: &mut Surface, popup: Option<&Popup>, r: Rect, keyboard: bool) {
        let k = ui.scale;
        let p = ui.palette;
        let locked = self.action == Action::Disabled;
        let work = matches!(self.icon, Some(Icon::Work(..)));
        let pressed = matches!(&self.action,Action::Open(panel) if popup.is_some_and(|pop| &pop.kind==panel));
        let hover = surface.feedback.hover(ui, r, !locked && ui.hovered(r));
        if work {
            ui.gfx.dl.round_rect(r.inset(0., 2. * k), if pressed { p.pressed } else { hover.unwrap_or(p.input) }, r.h / 2.)
        } else if let Some(color) = if pressed { Some(p.pressed) } else { hover } {
            ui.gfx.dl.round_rect(r.inset(0., k), color, 6. * k)
        }
        let color = if matches!(self.icon, Some(Icon::Shield(true) | Icon::More(true))) {
            p.amber
        } else if pressed || !locked && ui.hovered(r) || matches!(self.icon, Some(Icon::Model(_)) | None) {
            p.text
        } else {
            p.secondary
        };
        let center = r.y + r.h / 2.;
        let mut text = r.inset(5. * k, 0.);
        if self.chevron() {
            if pressed || work || ui.hovered(r) || keyboard {
                ui.gfx.dl.chevron((r.right() - 9. * k, center + k), 7. * k, if work { -90. } else { 90. }, 1.25 * k, p.decoration);
            }
            text.w -= 13. * k;
        }
        if let Some(icon) = self.icon {
            let ink = match icon {
                Icon::Work(true, true, _) => crate::duration::working(ui),
                Icon::Work(true, false, _) => p.blue,
                Icon::Work(false, true, _) => p.green,
                _ => color,
            };
            draw_icon(ui, icon, if self.label.is_empty() { r.x + r.w / 2. } else { text.x + if self.badge() { 4. } else { 7. } * k }, center, ink);
            let advance = if self.badge() { 12. } else { 20. } * k;
            text.x += advance;
            text.w -= advance;
        }
        if !self.label.is_empty() {
            ui.label(text, &self.label, Style::Control, color);
        }
        if let Some(node) = surface.put(r, self.action, Role::Button, &self.name) {
            node.help = self.help.or_else(|| (self.label.is_empty() || self.icon.is_none()).then_some(self.name))
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(in crate::app) enum FooterMode {
    #[default]
    Full,
    Tight,
    Short,
    Target,
    Project,
    Context,
    Permission,
    Count,
    Speed,
    Effort,
    Name,
    Compact,
    More,
    Menu,
}

pub(super) struct Footer<'a> {
    left: Vec<Control<'a>>,
    right: Vec<Control<'a>>,
    pub(super) mode: FooterMode,
    count: usize,
    model: String,
    effort: String,
    line: f32,
}

fn width(controls: &[Control]) -> f32 {
    controls.iter().map(|c| c.width).sum()
}

impl<'a> Footer<'a> {
    fn controls(app: &App, c: &Chat, project: &'a str, now: i64) -> Self {
        let models = models::catalogue(&app.setup, &c.meta);
        let l = app.lang();
        let id = c.meta.id;
        let applied = c.applied();
        let next = c.next_settings(models);
        let (model, effort) = app.model_names_for(c, models, &next);
        let running = c.status.turn.as_ref().map(|_| models::names(l, models, applied));
        let target = match &c.meta.root.target {
            Target::Local => Cow::Borrowed(l.t(L::Local)),
            t => Cow::Owned(l.target(t)),
        };
        let permission = l.permission(next.permissions);
        let select = |sel, icon, key, label: Cow<'a, str>, long: Option<&str>, current: Option<&str>| {
            let locked = c.scope != Scope::Foreground || c.started && matches!(sel, Selector::Project | Selector::Target);
            let value = long.unwrap_or(&label);
            let name = if sel == Selector::Effort && value != c.meta.provider.label() { [l.t(key), " · ", c.meta.provider.label(), " · ", value].concat() } else { [l.t(key), " · ", value].concat() };
            let help = if let Some(current) = current {
                Some([&name, "\n", l.t(L::Pending), "\n", l.t(L::Applied), " · ", current].concat())
            } else if c.scope != Scope::Foreground {
                Some([&name, " · ", l.t(L::Read)].concat())
            } else if locked {
                Some([&name, " · ", l.t(L::Locked)].concat())
            } else {
                None
            };
            Control { icon: Some(icon), label, name, help, action: if locked { Action::Disabled } else { Action::Open(Panel::Select(id, sel)) }, width: 0. }
        };
        let (env_icon, env) = match &c.meta.root.target {
            Target::Local => (Icon::Desktop, target.clone()),
            Target::Wsl(w) => (Icon::Terminal, format!("WSL · {}", w.distro).into()),
        };
        let project_icon = app.icons.get(&c.meta.project).filter(|_| app.settings.project_icons).copied();
        let mut left = vec![select(Selector::Project, Icon::Folder(project_icon), L::Project, project.into(), None, None), select(Selector::Target, env_icon, L::Target, env, Some(&target), None)];
        let mut count = 0;
        if !c.workers.all().is_empty() || c.scope != Scope::Foreground {
            let active = c.workers.active();
            let a = l.count(WorkerKind::Agent, active.agents);
            let t = l.count(WorkerKind::Task, active.tasks);
            let completed = c.workers.all().iter().filter(|w| w.status == WorkerStatus::Completed).count();
            let done = if completed == 0 { format!("{} · {}", if l.0 { "История" } else { "History" }, c.workers.all().len()) } else { format!("{} · {completed}", if l.0 { "Завершено" } else { "Completed" }) };
            let (label, amount) = match active.indicator() {
                Some(Indicator::Agents(n)) => (&a, n),
                Some(Indicator::Tasks(n)) => (&t, n),
                None => (&done, if completed > 0 { completed } else { c.workers.all().len() }),
            };
            count = amount;
            let name = if active.indicator().is_some() { format!("{a} · {t}") } else { done.clone() };
            let active = active.indicator().is_some();
            let accent = if active { app.settings.appearance.shimmer && c.work_activity() == Activity::Running && c.work_start().is_none_or(|start| (0..365 * 86400000_i64).contains(&now.saturating_sub(start))) } else { completed == c.workers.all().len() };
            left.push(Control { icon: Some(Icon::Work(active, accent, false)), label: label.to_owned().into(), name: name.clone(), action: Action::Open(Panel::Workers(id, None)), help: Some(name), width: 0. });
        }
        let combined = |name: &str, level: &str| {
            let name = if name == l.t(L::DefaultModel) { c.meta.provider.label() } else { name };
            if level == l.t(L::DefaultEffort) {
                name.to_string()
            } else {
                [name, " · ", level].concat()
            }
        };
        let value = combined(&model, &effort);
        let pending = running.map(|(name, level)| combined(&name, &level)).filter(|now| *now != value);
        let mut right = vec![
            select(Selector::Effort, Icon::Model(c.meta.provider), L::Model, value.into(), None, pending.as_deref()),
            select(Selector::Permission, Icon::Shield(next.permissions == PermissionMode::Full), L::Permissions, permission.into(), None, (applied.permissions != next.permissions).then_some(l.permission(applied.permissions))),
        ];
        if c.scope == Scope::Foreground && app.settings.enabled(c.meta.provider) {
            let usage = c.context_usage(models);
            let visible = match (c.meta.provider, app.settings.codex_ui.statusline.as_str()) {
                (ProviderKind::Codex, "context" | "all") => true,
                (ProviderKind::Codex, "auto") | (ProviderKind::Claude | ProviderKind::Acp(_), _) => usage.is_some(),
                _ => false,
            };
            if visible {
                right.insert(1, Control::context(id, l, usage));
            }
        }
        if !app.settings.enabled(c.meta.provider) {
            let enable = l.t(L::EnableProvider);
            let name = if c.started { format!("{} · {enable}", c.meta.provider.label()) } else { enable.to_owned() };
            right = vec![Control { icon: Some(Icon::Model(c.meta.provider)), label: name.clone().into(), name, action: Action::ManageProviders, help: Some(enable.into()), width: 0. }];
        }
        Self { left, right, mode: FooterMode::Full, count, model, effort, line: 0. }
    }

    fn shorten_effort(&mut self, l: Lang) {
        self.effort = l.t(L::ExtraHighShort).to_owned();
        self.right[0].label = format!("{} · {}", self.model, self.effort).into();
    }

    pub(super) fn new<B: TextBackend>(ui: &mut Ui<'_, B>, app: &App, c: &Chat, project: &'a str, r: Rect) -> Self {
        let mut row = Self::controls(app, c, project, ui.now_ms);
        let k = ui.scale;
        use FooterMode::*;
        let narrow = r.w <= 460. * k || c.footer_mode >= Count && r.w < 466. * k;
        row.line = (ui.line_height(Style::Control) + 8. * k).max(28. * k);
        let l = app.lang();
        let enabled = app.settings.enabled(c.meta.provider);
        if narrow {
            row.left[0].icon_only(k);
            row.left[1].icon_only(k);
            for control in row.right.iter_mut().skip(1) {
                control.icon_only(k);
            }
            if enabled && row.effort == l.t(L::ExtraHigh) {
                row.shorten_effort(l);
            }
            row.right[0].measure(ui);
            row.mode = Permission;
        } else {
            for control in row.left.iter_mut().chain(&mut row.right) {
                control.measure(ui);
            }
        }
        let full = c.meta.settings.permissions == PermissionMode::Full;
        let settings = ui.say("Chat settings", "Параметры чата");
        let more = |only: bool| Control { icon: Some(Icon::More(only && full)), label: Cow::Borrowed(""), name: settings.to_owned(), action: Action::Open(Panel::Select(c.meta.id, Selector::Composer)), help: None, width: (26. * k).min(r.w) };
        let reserve = if narrow { ui.measure("888", Style::Control).ceil() + 24. * k } else { 0. };
        loop {
            let gap = if row.mode == Full { 12. } else { 3. } * k;
            let spare = if !narrow && row.mode < c.footer_mode { 6. * k } else { 0. };
            let left = if narrow && row.mode < More { width(&row.left[..2]) + reserve.max(row.left.get(2).map_or(0., |c| c.width)) } else { width(&row.left) };
            let available = r.w - left - width(&row.right[1..]) - gap - spare;
            if (!narrow || row.mode >= Count) && row.right[0].width <= available {
                break;
            }
            row.mode = match row.mode {
                Full => Tight,
                Tight => {
                    if c.meta.root.target.is_local() {
                        row.left[1].label = l.t(L::LocalShort).into();
                        row.left[1].measure(ui);
                    }
                    if enabled && c.meta.settings.permissions == PermissionMode::Ask {
                        if let Some(permission) = row.right.last_mut() {
                            permission.label = l.t(L::ShortAsk).into();
                            permission.measure(ui);
                        }
                    }
                    if enabled && row.effort == l.t(L::ExtraHigh) {
                        row.shorten_effort(l);
                        row.right[0].measure(ui);
                    }
                    Short
                }
                Short => {
                    row.left[1].icon_only(k);
                    Target
                }
                Target => {
                    row.left[0].icon_only(k);
                    Project
                }
                Project => {
                    if row.right.len() == 3 {
                        row.right[1].icon_only(k);
                    }
                    Context
                }
                Context => {
                    if enabled {
                        if let Some(permission) = row.right.last_mut() {
                            permission.icon_only(k);
                        }
                    }
                    Permission
                }
                Permission => {
                    if let Some(work) = row.left.get_mut(2) {
                        if let Some(Icon::Work(_, _, badge)) = &mut work.icon {
                            *badge = true;
                        }
                        work.label = row.count.to_string().into();
                        work.measure(ui);
                    }
                    Count
                }
                Count => {
                    if !enabled {
                        row.right[0].icon_only(k);
                    } else if c.meta.settings.fast && row.model.ends_with(" · Fast") {
                        row.model.truncate(row.model.len() - " · Fast".len());
                        row.right[0].label = if row.effort == l.t(L::DefaultEffort) { row.model.clone() } else { format!("{} · {}", row.model, row.effort) }.into();
                        row.right[0].measure(ui);
                    }
                    Speed
                }
                Speed => {
                    if enabled {
                        if row.model == l.t(L::DefaultModel) {
                            row.model = c.meta.provider.label().to_owned();
                        }
                        row.right[0].label = row.model.clone().into();
                        row.right[0].measure(ui);
                    }
                    Effort
                }
                Effort => {
                    if enabled {
                        row.right[0].icon = None;
                        row.right[0].measure(ui);
                    }
                    Name
                }
                Name => Compact,
                Compact | More => {
                    if enabled && available >= 56. * k {
                        let label = compact_model(ui, &row.model, available - 12. * k, app, c);
                        row.right[0].label = label.into();
                        row.right[0].measure(ui);
                        if row.right[0].width <= available {
                            break;
                        }
                    }
                    if row.mode == More {
                        row.left.clear();
                        row.right = vec![more(true)];
                        Menu
                    } else {
                        row.left.drain(..2);
                        row.left.insert(0, more(false));
                        if row.right.len() == 3 {
                            row.right.remove(1);
                        }
                        More
                    }
                }
                Menu => break,
            };
        }
        row
    }

    pub(super) fn height(&self, k: f32) -> f32 {
        self.line + 9. * k
    }

    pub(super) fn draw<B: TextBackend>(self, ui: &mut Ui<'_, B>, surface: &mut Surface, popup: Option<&Popup>, input: Rect, focused: Option<&Action>) {
        let right = input.right() - width(&self.right);
        let y = input.bottom() + 3. * ui.scale;
        for (items, mut x) in [(self.left, input.x), (self.right, right)] {
            for item in items {
                let zone = Rect::new(x, y, item.width, self.line);
                let keyboard = Some(&item.action) == focused;
                item.draw(ui, surface, popup, zone, keyboard);
                x = zone.right();
            }
        }
    }
}

impl App {
    pub(in crate::app) fn composer_options(&self, c: &Chat) -> Vec<Item> {
        let project = if c.meta.projectless() { self.lang().t(L::Projectless) } else { self.projects.iter().find(|p| p.id == c.meta.project).map_or(self.lang().t(L::Project), |p| &p.name) };
        let row = Footer::controls(self, c, project, now_ms());
        row.left
            .into_iter()
            .chain(row.right)
            .map(|item| {
                let help = item.help.unwrap_or_else(|| item.name.clone());
                Item::new(item.name, item.action).help(help)
            })
            .collect()
    }
}

fn compact_model<B: TextBackend>(ui: &mut Ui<'_, B>, name: &str, width: f32, app: &App, c: &Chat) -> String {
    let abbreviate = |label: &str| {
        let (warning, base) = label.strip_prefix("⚠ ").map_or(("", label), |base| ("⚠ ", base));
        for (prefix, short) in [("GPT-", "G"), ("Opus ", "O"), ("Sonnet ", "S"), ("Haiku ", "H")] {
            if let Some(version) = base.strip_prefix(prefix).filter(|v| v.starts_with(|c: char| c.is_ascii_digit())) {
                return format!("{warning}{short}{version}");
            }
        }
        label.to_owned()
    };
    let short = abbreviate(name);
    let compact = rows::middle(ui, &short, width, Style::Control);
    let models = models::catalogue(&app.setup, &c.meta);
    let Some(active) = ModelInfo::lookup(models, c.next_settings(models).model.as_deref()) else { return compact.into_owned() };
    let (left, right) = compact.split_once('…').unwrap_or((&compact, ""));
    let conflict = models.iter().filter(|model| model.id != active.id).any(|model| {
        let other = abbreviate(&models::label(app.lang(), model));
        if right.is_empty() {
            other == left
        } else {
            other.starts_with(left) && other.ends_with(right)
        }
    });
    if conflict {
        if ui.measure(&active.id, Style::Control) <= width {
            return active.id.clone();
        }
        if let Some(index) = models.iter().position(|model| model.id == active.id) {
            let suffix = format!(" #{}", index + 1);
            let remaining = width - ui.measure(&suffix, Style::Control);
            if remaining > ui.measure("…", Style::Control) {
                return format!("{}{suffix}", rows::middle(ui, &short, remaining, Style::Control));
            }
            return suffix.trim_start().to_owned();
        }
    }
    compact.into_owned()
}

#[cfg(test)]
mod tests;
