use super::*;

impl App {
    pub(super) fn phone_label(&self) -> &'static str {
        let l = self.lang();
        match self.phone {
            PhoneStatus::Linked(_) => {
                if l.0 {
                    "Подключён"
                } else {
                    "Connected"
                }
            }
            PhoneStatus::Starting | PhoneStatus::Pairing { .. } | PhoneStatus::Verify { .. } => {
                if l.0 {
                    "Сопряжение"
                } else {
                    "Pairing"
                }
            }
            _ => l.t(L::Off),
        }
    }

    pub(super) fn phone_request(&mut self, request: PhoneRequest) {
        if self.popup.as_ref().is_none_or(|p| p.kind != Panel::Phone) || !self.phone_items().iter().any(|i| i.action == Action::Phone(request)) {
            return;
        }
        self.phone = PhoneStatus::Starting;
        self.effects.push(Effect::Phone(request));
    }

    pub(super) fn phone_items(&self) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let info = |text: &str| Item::new(text, Action::Disabled).decor(Decor::Footnote);
        let button = |text: &str, request| Item::new(text, Action::Phone(request));
        let cancel = button(l.t(L::Cancel), PhoneRequest::Revoke);
        let mut rows = Vec::new();
        match &self.phone {
            PhoneStatus::Off | PhoneStatus::Expired | PhoneStatus::Failed => {
                if matches!(self.phone, PhoneStatus::Expired) {
                    rows.push(info(say("Pairing timed out", "Время сопряжения истекло")));
                }
                if matches!(self.phone, PhoneStatus::Failed) {
                    rows.push(info(say("Could not start. Check the network.", "Не удалось подключиться. Проверьте сеть.")));
                }
                rows.push(info(say("Android · Read status on your local network", "Android · Статусы в локальной сети")));
                rows.push(info(say("No chat text, file names or controls", "Без текста чатов, имён файлов и команд")));
                rows.push(button(say("Choose a private network", "Выбрать локальную сеть"), PhoneRequest::Networks));
            }
            PhoneStatus::Starting => rows.push(info(say("Connecting…", "Подключение…"))),
            PhoneStatus::Networks(ips) => {
                if ips.is_empty() {
                    rows.push(info(say("No private IPv4 address found", "Нет локального адреса IPv4")));
                } else {
                    rows.push(info(say("Listen only on the address you choose", "Открыть доступ только на выбранном адресе")));
                }
                for &ip in ips {
                    rows.push(button(&format!("{} · {ip}", say("Start pairing", "Начать сопряжение")), PhoneRequest::Listen(ip)));
                }
                rows.push(cancel);
            }
            PhoneStatus::Pairing { address, .. } => {
                rows.push(info(say("Scan with Syntra for Android within 2 minutes", "Сканируйте в Syntra для Android за 2 минуты")));
                rows.push(info(&address.to_string()));
                rows.push(cancel);
            }
            PhoneStatus::Verify { peer, code, request } => {
                rows.push(info(&format!("Android · {peer}")));
                rows.push(info(say("Confirm only if both screens show the same code", "Подтвердите, только если коды совпадают")));
                rows.push(cancel);
                rows.push(button(&format!("{}  ·  {:04} {:04}", say("Allow status only", "Разрешить просмотр"), code / 10000, code % 10000), PhoneRequest::Confirm(*request)));
            }
            PhoneStatus::Linked(peer) => {
                rows.push(info(&format!("{} · {peer}", say("Read-only access", "Только чтение"))));
                rows.push(info(say("Access ends when Syntra closes", "Доступ действует до выхода из Syntra")));
                rows.push(button(say("Revoke access and stop sharing", "Отозвать доступ и отключить"), PhoneRequest::Revoke));
            }
        }
        rows
    }
}

pub(super) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, status: &PhoneStatus, r: Rect) {
    let PhoneStatus::Pairing { width, modules, .. } = status else { return };
    if r.w <= 0. || *width == 0 {
        return;
    }
    let grid = *width + 8;
    let unit = (r.w / grid as f32).floor();
    if unit < 1. {
        center_hint(ui, r);
        return;
    }
    let size = unit * grid as f32;
    let x = (r.x + (r.w - size) / 2.).round();
    let y = (r.y + (r.h - size) / 2.).round();
    ui.gfx.dl.rect(Rect::new(x, y, size, size), Color::rgb(0xffffff));
    for (row, data) in modules.chunks(*width).enumerate() {
        let mut i = 0;
        while i < data.len() {
            if !data[i] {
                i += 1;
                continue;
            }
            let start = i;
            while i < data.len() && data[i] {
                i += 1;
            }
            ui.gfx.dl.rect(Rect::new(x + (start + 4) as f32 * unit, y + (row + 4) as f32 * unit, (i - start) as f32 * unit, unit), Color::rgb(0));
        }
    }
}

fn center_hint<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect) {
    let message = ui.say("Enlarge the window", "Увеличьте окно");
    super::paint::center(ui, r, message, Style::Caption, ui.palette.secondary);
}
