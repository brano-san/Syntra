use super::*;
use crate::icon::SIDES;

pub(in crate::app) const ICON_EXTENSIONS: &[&str] = &["png", "svg", "ico", "webp", "jpg", "jpeg", "gif", "xml"];

#[derive(Clone, Copy)]
pub(in crate::app) struct ProjectIcon {
    pub key: u64,
    variants: [u64; SIDES.len()],
    width: u32,
    height: u32,
    contrast_on_dark: Option<bool>,
}

fn contrast(image: &DecodedImage) -> Option<bool> {
    let mut transparent = false;
    let mut low = u8::MAX;
    let mut high = 0;
    for &[r, g, b, a] in image.rgba.as_chunks::<4>().0 {
        if a < 24 {
            transparent = true;
            continue;
        }
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        if max - min > 16 {
            return None;
        }
        low = low.min(min);
        high = high.max(max);
    }
    if !transparent || low > high {
        return None;
    }
    if low >= 172 {
        Some(false)
    } else if high <= 105 {
        Some(true)
    } else {
        None
    }
}

impl ProjectIcon {
    fn new(image: &DecodedImage) -> Self {
        Self { key: token(), width: image.width, height: image.height, variants: [0; SIDES.len()], contrast_on_dark: contrast(image) }
    }
    pub(in crate::app) fn keys(&self) -> impl Iterator<Item = u64> + '_ {
        [self.key].into_iter().chain(self.variants).filter(|key| *key != 0)
    }
    fn release(&self, queue: &mut Vec<u64>) {
        queue.extend(self.keys());
    }
    pub(in crate::app) fn draw<B: TextBackend>(&self, ui: &mut Ui<'_, B>, r: Rect) -> bool {
        let side = r.w.min(r.h).round();
        let wanted = SIDES.partition_point(|v| (*v as f32) < side);
        let keys = self.variants[wanted..].iter().copied().chain([self.key]).chain(self.variants[..wanted].iter().rev().copied());
        let Some(key) = keys.into_iter().find(|&key| key != 0 && ui.gfx.textures.get(key).is_some()) else {
            ui.gfx.textures.miss(self.key);
            return false;
        };
        let r = Rect::new((r.x + (r.w - side) * 0.5).round(), (r.y + (r.h - side) * 0.5).round(), side, side);
        if self.contrast_on_dark == Some(ui.palette.dark) {
            ui.gfx.dl.round_rect(r, ui.palette.text.alpha(162), side * 0.24);
        }
        ui.gfx.image(key, fit_rect(self.width, self.height, r))
    }
}

fn description(info: &IconInfo) -> String {
    let (w, h) = info.original;
    if w == 0 || h == 0 {
        info.format.clone()
    } else {
        format!("{} · {w} × {h}", info.format)
    }
}

impl App {
    pub(in crate::app) fn clear_icon(&mut self, project: ProjectId) {
        self.icon_requests.remove(&project);
        if let Some(icon) = self.icons.remove(&project) {
            icon.release(&mut self.released_textures);
        }
    }

    pub(in crate::app) fn restore_missing_icons(&mut self, missing: &[u64]) {
        let icons = self.icons.iter().map(|(&id, icon)| (id, icon.key)).filter(|(id, key)| missing.contains(key) && self.icon_requests.insert(*id)).collect::<Vec<_>>();
        self.effects.extend(icons.chunks(8).map(|batch| Effect::RestoreIcons(batch.to_vec())));
    }

    pub(in crate::app) fn settle_icons(&mut self, textures: &syntra_gfx::texture::TexturePool, stored: &[u64], failed: &[u64]) {
        let mut lost = failed.iter().any(|key| !self.icons.values().any(|icon| icon.keys().any(|own| own == *key)));
        for (&project, icon) in &self.icons {
            if !icon.keys().any(|key| stored.contains(&key) || failed.contains(&key)) {
                continue;
            }
            if icon.keys().any(|key| textures.get(key).is_some()) {
                self.icon_requests.remove(&project);
            } else {
                self.icon_requests.insert(project);
                lost = true;
            }
        }
        if lost {
            self.error(self.lang().t(L::IconError))
        }
    }

    pub(in crate::app) fn install_icon(&mut self, project: ProjectId, state: IconState) {
        let mut images = match state {
            IconState::None => {
                self.clear_icon(project);
                return;
            }
            IconState::Corrupt(m) => return self.error(m),
            IconState::Missing => return self.error(self.lang().t(L::IconMissing)),
            IconState::Ready(image) => vec![image],
            IconState::Scaled(images) => images,
        };
        let Some(last) = images.pop() else { return };
        let mut icon = ProjectIcon::new(&last);
        self.clear_icon(project);
        for image in images {
            if let Ok(index) = SIDES.binary_search(&image.width.max(image.height)) {
                let key = token();
                icon.variants[index] = key;
                self.images.push((key, image));
            }
        }
        self.images.push((icon.key, last));
        self.icons.insert(project, icon);
    }

    pub(in crate::app) fn icon_choices(&mut self, project: ProjectId, choices: Vec<IconChoice>) {
        let Some(popup) = self.popup.as_mut().filter(|p| p.kind == Panel::ProjectIcons(project)) else { return };
        self.released_textures.append(&mut self.icon_previews);
        popup.icon_choices = Some(
            choices
                .into_iter()
                .take(24)
                .map(|choice| {
                    let icon = ProjectIcon::new(&choice.preview);
                    self.icon_previews.push(icon.key);
                    self.images.push((icon.key, choice.preview));
                    (choice.info, icon)
                })
                .collect(),
        );
        self.refresh_choices();
    }

    pub(in crate::app) fn icon_mode(&self, project: ProjectId) -> &'static str {
        let ru = self.lang().0;
        let manual = self.icon_info.get(&project).map_or_else(|| self.icons.contains_key(&project), |s| s.manual);
        match (ru, manual) {
            (true, true) => "Вручную",
            (false, true) => "Manual",
            (true, false) => "Авто",
            (false, false) => "Auto",
        }
    }

    pub(in crate::app) fn icon_entries(&self, p: &Popup, project: ProjectId) -> Vec<Item> {
        let l = self.lang();
        let current = self.icon_info.get(&project);
        let mode = self.icon_mode(project);
        let image = self.icons.get(&project);
        let heading = current.map_or_else(|| self.projects.iter().find(|pr| pr.id == project).map_or_else(String::new, |pr| pr.name.clone()), |info| resources::filename(&info.path).to_owned());
        let label = current.map_or_else(|| mode.to_owned(), |info| format!("{mode} · {}", description(info)));
        let path = current.map_or("", |s| s.path.as_str());
        let mut rows = vec![
            Item::new(heading, Action::Disabled).help(path).value(&label),
            Item::new(l.t(L::ChangeIcon), Action::Icon(project, false)).help(if l.0 { "Можно перетащить файл на проект в боковой панели" } else { "You can also drop a file on the project in the sidebar" }),
            Item::new(l.t(L::RefreshIcon), Action::RefreshIcon(project)).help(if l.0 { "Обновить из выбранного источника" } else { "Refresh from the current source" }),
        ];
        let manual = current.map_or(image.is_some(), |i| i.manual);
        let help = if l.0 { "Использовать значок из проекта и следить за изменениями" } else { "Use the project’s icon and track changes" };
        rows.push(Item::new(l.t(if manual { L::ResetIcon } else { L::DetectIcon }), Action::Icon(project, true)).help(help));
        match &p.icon_choices {
            None => rows.push(Item::new(if l.0 { "Ищу значки проекта…" } else { "Looking for project icons…" }, Action::Disabled)),
            Some(icons) if icons.is_empty() => rows.push(Item::new(if l.0 { "В проекте не найдено значков" } else { "No icons found in this project" }, Action::Disabled)),
            Some(icons) => {
                for (info, _) in icons {
                    let mut row = Item::new(resources::filename(&info.path), Action::ChooseIcon(project, info.path.clone())).help(&info.path).value(&description(info));
                    row.checked = Some(current.is_some_and(|s| s.path == info.path));
                    rows.push(row);
                }
            }
        }
        rows
    }

    pub(in crate::app) fn icon_drop_target(&self, x: f32, y: f32) -> Option<ProjectId> {
        if self.capture.is_some() || self.gallery.visible() {
            return None;
        }
        if let Some(popup) = &self.popup {
            return match popup.kind {
                Panel::ProjectIcons(id) if self.surface.tree.nodes.iter().any(|node| node.id == popup.field && node.bounds.contains(x, y)) => Some(id),
                _ => None,
            };
        }
        self.surface.hits.iter().find_map(|h| match self.surface.actions[h.action].1 {
            Action::Expand(id) if h.area.contains(x, y) => Some(id),
            _ => None,
        })
    }

    pub(in crate::app) fn drop_icon(&mut self, id: ProjectId, paths: &[std::path::PathBuf]) {
        let [path] = paths else { return self.error(if self.lang().0 { "Перетащите один файл значка." } else { "Drop one icon file at a time." }) };
        if path.extension().and_then(|ext| ext.to_str()).is_none_or(|ext| !ICON_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e))) {
            return self.error(if self.lang().0 { "Выберите PNG, SVG, JPEG, GIF, WebP, ICO или Android XML." } else { "Choose PNG, SVG, JPEG, GIF, WebP, ICO or Android XML." });
        }
        self.popup = None;
        self.effects.push(Effect::SetProjectIcon { project: id, source: Some(path.clone()) });
    }
}
