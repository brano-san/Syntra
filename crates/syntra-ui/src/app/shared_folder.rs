use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Review {
    pub(super) session: SessionId,
    root: TargetPath,
    provider: ProviderKind,
    revision: u64,
    filled: bool,
    owners: Vec<SessionId>,
    includes_background: bool,
    copy: bool,
}

impl Review {
    fn warning(&self, l: Lang) -> String {
        if self.includes_background {
            return if l.0 { "Эту папку используют фоновые задачи других чатов" } else { "Background tasks from other chats are using this folder" }.into();
        }
        match (l.0, self.owners.len()) {
            (true, 1) => "В этой папке работает ещё один чат".into(),
            (false, 1) => "Another chat is active in this folder".into(),
            (true, n) => format!("Других активных чатов в этой папке · {n}"),
            (false, n) => format!("Other active chats in this folder · {n}"),
        }
    }

    fn location(&self, l: Lang) -> String {
        format!("{} · {}", l.target(&self.root.target), self.root.path)
    }
}

fn actions(l: Lang) -> (&'static str, &'static str) {
    if l.0 {
        ("Показать чат", "Выбрать папку")
    } else {
        ("Show chat", "Choose folder")
    }
}

impl App {
    pub(super) fn shared_folder(&self, c: &Chat) -> Option<Review> {
        if c.started || c.scope != Scope::Foreground || c.meta.root.path.is_empty() || !self.settings.enabled(c.meta.provider) {
            return None;
        }
        let mut owners = Vec::new();
        let mut includes_background = false;
        for owner in self.chats.values().filter(|other| other.meta.id != c.meta.id && other.meta.root == c.meta.root && other.using_resources()) {
            includes_background |= owner.work_activity() == Activity::Quiet;
            owners.push(owner.meta.id);
        }
        if owners.is_empty() {
            return None;
        }
        owners.sort_unstable();
        let draft = &c.editor.draft;
        let filled = c.attaching == 0 && (!draft.text.trim().is_empty() || !draft.attachments.is_empty());
        Some(Review { session: c.meta.id, root: c.meta.root.clone(), provider: c.meta.provider, revision: draft.revision, filled, owners, includes_background, copy: self.can_copy(c) })
    }

    pub(super) fn shared_folder_items(&self, review: Arc<Review>) -> Vec<Item> {
        let l = self.lang();
        let cancel = Item::new(l.t(L::Cancel), Action::Dismiss);
        let id = review.session;
        if self.chats.get(&id).and_then(|c| self.shared_folder(c)).as_ref() != Some(&review) {
            let changed = if l.0 { "Состояние изменилось. Проверьте папку ещё раз." } else { "The folder or chat changed. Check again." };
            return vec![Item::new(changed, Action::Disabled).decor(Decor::Heading), cancel];
        }
        let (show, choose) = actions(l);
        let location = review.location(l);
        let mut items = vec![Item::new(review.warning(l), Action::Disabled).decor(Decor::Heading), Item::new(&location, Action::Disabled).help(&location).decor(Decor::Footnote)];
        for owner in &review.owners {
            if let Some(other) = self.chats.get(owner) {
                items.push(Item::new(show, Action::Reveal(*owner, None)).value(&other.title(l)).help(self.working_detail(other, &location, now_ms())));
            }
        }
        if self.chats.get(&id).is_some_and(|c| self.can_copy(c)) {
            items.push(Item::new(l.t(L::NewCopy), Action::NewCopy(id)));
        }
        items.push(Item::new(choose, Action::Open(Panel::Select(id, Selector::Project))));
        items.push(cancel);
        let send = if review.filled { Action::SendShared(review) } else { Action::Disabled };
        let label = if l.0 { "Отправить в эту папку" } else { "Send in this folder" };
        items.push(Item::new(l.t(L::QueueContinue), send).value(label));
        items
    }
}

pub(super) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, popup: Option<&Popup>, review: Review, area: Rect) {
    let k = ui.scale;
    let l = Lang(ui.russian);
    let p = ui.palette;
    let warning = review.warning(l);
    let location = review.location(l);
    let label = format!("{warning} · {location}");
    let (show, _) = actions(l);
    let review = Arc::new(review);
    let list = Action::Open(Panel::SharedFolder(review.clone()));
    let owners = match review.owners.as_slice() {
        [owner] => (show, Action::Reveal(*owner, None)),
        _ => (ui.say("Show chats", "Показать чаты"), list.clone()),
    };
    let copy = review.copy.then(|| (l.t(L::NewCopy), Action::NewCopy(review.session)));
    let send = if review.filled { Action::SendShared(review) } else { Action::Disabled };
    let mut controls = vec![owners, (l.t(L::QueueContinue), send)];
    let mut widths = controls.iter().map(|(name, _)| ui.measure(name, Style::Control).ceil() + 16. * k).collect::<Vec<_>>();
    let mut fits = true;
    if let Some(copy) = copy {
        let width = ui.measure(copy.0, Style::Control).ceil() + 16. * k;
        if widths.iter().sum::<f32>() + width <= area.w {
            controls.insert(1, copy);
            widths.insert(1, width);
        } else {
            fits = false;
        }
    }
    let row = ui.line_height(Style::Control).max(22. * k) + 6. * k;
    let full = fits && widths.iter().sum::<f32>().max(320. * k) <= area.w && area.h >= row + 24. * k;
    let head = Rect::new(area.x, area.y, area.w, if full { area.h - row - 6. * k } else { area.h.min(34. * k) });
    let text = if !full || ui.measure(&warning, Style::Caption) + 150. * k > head.w { ui.say("Shared folder", "Общая папка") } else { &warning };
    let width = ui.label(head, text, Style::Caption, p.amber) + 10. * k;
    let mut truncated = true;
    if width + 20. * k < head.w {
        let path = Rect::new(head.x + width, head.y, head.w - width - if full { 0. } else { 18. * k }, head.h);
        let compact = rows::middle(ui, &location, path.w, Style::Caption);
        truncated = compact != location || text != warning;
        ui.label(path, &compact, Style::Caption, p.secondary);
    }
    if full {
        if let Some(node) = surface.put(head, Action::Disabled, Role::Alert, &label).filter(|_| truncated) {
            node.show_help = true;
            node.help = Some(label);
        }
        let mut x = area.x - 8. * k;
        for ((name, action), width) in controls.into_iter().zip(widths) {
            let button = Rect::new(x, head.bottom(), width, row);
            surface.button(ui, button, action, name, name);
            x += width;
        }
    } else {
        let open = popup.is_some_and(|pop| matches!(&list, Action::Open(panel) if panel == &pop.kind));
        let arrow = disclosure::Arrow { center: (head.right() - 8. * k, head.y + head.h * 0.5), size: 7., stroke: 1.3, color: p.secondary };
        surface.disclosures.menu(ui, &list, open, arrow);
        if let Some(node) = surface.put(head, list, Role::Button, &label) {
            node.expanded = Some(open);
            node.show_help = true;
            node.help = Some(label);
        }
    }
}
