use super::*;

fn iso_ms(s: &str) -> Option<i64> {
    let (date, time) = s.split_once('T')?;
    let mut parts = date.split('-');
    let year = parts.next()?.parse::<i64>().ok()?;
    let month = parts.next()?.parse::<usize>().ok()?;
    let day = parts.next()?.parse::<i64>().ok()?;
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || parts.next().is_some() {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let lengths = [31, 28 + i64::from(leap), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=lengths[month - 1]).contains(&day) {
        return None;
    }
    let y = year - 1;
    let days = y * 365 + y / 4 - y / 100 + y / 400 + lengths[..month - 1].iter().sum::<i64>() + day - 1 - 719162;
    let clock = |s: &str| -> Option<i64> {
        let (h, m) = s.split_once(':')?;
        let (h, m) = (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?);
        (h < 24 && m < 60).then_some(i64::from(h) * 3600 + i64::from(m) * 60)
    };
    let (time, offset) = if let Some(t) = time.strip_suffix('Z') {
        (t, 0)
    } else {
        let at = time.find(['+', '-'])?;
        let offset = clock(time.get(at + 1..)?)?;
        (&time[..at], if time.as_bytes()[at] == b'-' { -offset } else { offset })
    };
    let (hm, sec) = time.rsplit_once(':')?;
    let (sec, frac) = sec.split_once('.').unwrap_or((sec, ""));
    let sec = sec.parse::<u8>().ok()?;
    if sec > 59 || !frac.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let ms = frac.bytes().chain(std::iter::repeat(b'0')).take(3).fold(0i64, |a, c| a * 10 + i64::from(c - b'0'));
    Some((days * 86400 + clock(hm)? + i64::from(sec) - offset) * 1000 + ms)
}

fn bucket(id: &str, name: Option<String>, v: &Value, fraction: bool) -> QuotaBucket {
    let used_percent = ["percent_precise", "utilization_precise", "percent", "utilization"].iter().find_map(|k| v[k].as_f64()).map(|n| if fraction { n * 100. } else { n }).filter(|n| (0.0..=100.0).contains(n)).map(|n| n as f32);
    let reset = v.get("resetsAt").unwrap_or(&v["resets_at"]);
    let resets_at_ms = reset.as_i64().and_then(|n| n.checked_mul(1000)).or_else(|| reset.as_str().and_then(iso_ms));
    let window_minutes = if id == "five_hour" {
        Some(300)
    } else if id == "seven_day" || id.starts_with("seven_day_") {
        Some(10080)
    } else {
        None
    };
    let status = match v["severity"].as_str().or(v["status"].as_str()) {
        Some("rejected" | "blocked" | "exhausted" | "at_limit") => BucketStatus::Exhausted,
        _ if used_percent == Some(100.) || v["at_limit"] == true => BucketStatus::Exhausted,
        Some("warning" | "critical" | "allowed_warning") => BucketStatus::Warning,
        _ => BucketStatus::Normal,
    };
    QuotaBucket { id: id.into(), name, window_minutes, used_percent, status, resets_at_ms }
}

fn windows(limits: &Value) -> Vec<QuotaBucket> {
    let mut result = Vec::new();
    for v in items(&limits["limits"]) {
        let (id, name) = match string(v, "kind") {
            "session" => ("five_hour".into(), None),
            "weekly_all" => ("seven_day".into(), None),
            "weekly_scoped" => {
                let scope = &v["scope"];
                let name = [&scope["model"], &scope["surface"], scope, v].iter().find_map(|obj| obj["display_name"].as_str()).or(v["scope_key"].as_str());
                let Some(key) = v["scope_key"].as_str().or(name) else { continue };
                (format!("seven_day_{key}"), name.map(str::to_owned))
            }
            _ => continue,
        };
        result.push(bucket(&id, name, v, false))
    }
    if let Some(fields) = limits.as_object() {
        for (id, v) in fields {
            if !v.is_object() || !(id == "five_hour" || id == "seven_day" || id.starts_with("seven_day_") && id != "seven_day_breakdown") {
                continue;
            }
            let name = v["display_name"].as_str().or(id.strip_prefix("seven_day_")).map(str::to_owned);
            let fallback = bucket(id, name, v, false);
            if let Some(row) = result.iter_mut().find(|row| &row.id == id) {
                row.used_percent = row.used_percent.or(fallback.used_percent);
                row.resets_at_ms = row.resets_at_ms.or(fallback.resets_at_ms)
            } else {
                result.push(fallback)
            }
        }
    }
    for v in items(&limits["model_scoped"]) {
        if let Some(name) = v["display_name"].as_str() {
            if !result.iter().any(|b| b.name.as_deref() == Some(name)) {
                result.push(bucket(&format!("seven_day_{}", name.to_lowercase()), Some(name.into()), v, false))
            }
        }
    }
    let credits = &limits["extra_usage"];
    if credits["is_enabled"] == true {
        result.push(bucket("extra_usage", Some("Credits".into()), credits, false));
    }
    result
}

impl ClaudeAdapter {
    fn observe(&self, out: &mut Outbox, coverage: QuotaCoverage, availability: QuotaAvailability, buckets: Vec<QuotaBucket>, blocked: Option<bool>) {
        out.account.push(AgentEvent::Quota(QuotaObservation { account: self.account.clone(), plan: self.plan.clone(), coverage, availability, buckets, blocked }))
    }

    pub(super) fn usage(&mut self, asked_ms: i64, success: bool, data: &Value, error: &str, out: &mut Outbox) {
        let coverage = QuotaCoverage::Full { asked_ms };
        let anonymous = success && self.no_login_source && data["rate_limits_available"] == false && data["subscription_type"].is_null();
        if anonymous || !success && signed_out(error) {
            self.sign_out(out);
            return;
        }
        if self.asks_only && self.no_login_source && !success {
            let detail = failure(error, self.secret_sent).unwrap_or(phrase!("Could not verify Claude sign-in. Check your account in Claude Code and retry.", "Не удалось проверить вход в Claude. Проверьте аккаунт в Claude Code и повторите попытку."));
            out.account.push(AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, detail: detail.into(), resumable: false });
            return;
        }
        if let Some(plan) = data["subscription_type"].as_str() {
            self.plan = Some(plan.into())
        }
        let availability = if !success {
            let reason = failure(error, self.secret_sent).unwrap_or(phrase!("Claude Code could not read usage limits. Check your sign-in and refresh usage.", "Claude Code не смог получить лимиты. Проверьте вход в аккаунт и обновите данные о расходе."));
            QuotaAvailability::Failed { reason: reason.into() }
        } else if data["rate_limits_available"] == false {
            QuotaAvailability::Unsupported
        } else {
            QuotaAvailability::Reported
        };
        let available = availability == QuotaAvailability::Reported;
        let buckets = if available { windows(&data["rate_limits"]) } else { Vec::new() };
        self.observe(out, coverage, availability, buckets, available.then(|| data["blocked"].as_bool()).flatten())
    }

    pub(super) fn rate(&mut self, data: &Value, now: i64, eligible: bool, out: &mut Outbox) {
        let mut buckets = Vec::new();
        if let Some(entries) = data["unifiedWindows"].as_object() {
            for (id, v) in entries.iter().filter(|(_, v)| v.is_object()) {
                buckets.push(bucket(id, v["display_name"].as_str().map(str::to_owned), v, true))
            }
        }
        if let Some(id) = data["rateLimitType"].as_str() {
            if let Some(window) = buckets.iter_mut().find(|b| b.id == id) {
                if matches!(data["status"].as_str(), Some("rejected" | "blocked")) {
                    window.status = BucketStatus::Exhausted;
                    window.resets_at_ms = bucket(id, None, data, true).resets_at_ms.or(window.resets_at_ms);
                }
            } else {
                buckets.push(bucket(id, None, data, true))
            }
        }
        let blocked = match string(data, "status") {
            "allowed" | "allowed_warning" => Some(false),
            "rejected" | "blocked" => Some(true),
            _ => None,
        };
        if eligible {
            if let Some(stream) = self.streams.get_mut(&Scope::Foreground) {
                stream.blocked_window = None;
                let id = string(data, "rateLimitType");
                let renewable = matches!(id, "five_hour" | "seven_day") || id.starts_with("seven_day_") && id.len() <= 96 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
                if blocked == Some(true) && renewable && data["isUsingOverage"] != true && data["overageStatus"] != "allowed" {
                    if let Some(turn) = stream.turn.clone() {
                        let mut limit = UsageLimit { turn, account: self.account.clone(), limit_id: id.into(), resets_at_ms: None, resumable: self.renewable, windows: Vec::new(), blocking_ids: vec![] };
                        let seen = QuotaObservation { account: self.account.clone(), plan: self.plan.clone(), availability: QuotaAvailability::Reported, buckets: buckets.clone(), coverage: QuotaCoverage::Patch, blocked };
                        let model = stream.model.as_deref().or(self.applied.model.as_deref());
                        limit.remember_windows(ProviderKind::Claude, model, &seen);
                        if let syntra_core::quota::LimitState::Waiting(at) = limit.assess(ProviderKind::Claude, model, &seen, now) {
                            limit.resets_at_ms = Some(at);
                        }
                        stream.blocked_window = Some(limit);
                    }
                }
            }
        }
        self.observe(out, QuotaCoverage::Patch, QuotaAvailability::Reported, buckets, blocked)
    }

    pub(super) fn blocked(&self, out: &mut Outbox) {
        self.observe(out, QuotaCoverage::Patch, QuotaAvailability::Reported, Vec::new(), Some(true))
    }

    pub(super) fn sign_out(&mut self, out: &mut Outbox) {
        if self.signed_out {
            return;
        }
        self.signed_out = true;
        self.account = None;
        self.plan = None;
        self.requests.retain(|_, r| !matches!(r, Control::Usage(_)));
        self.observe(out, QuotaCoverage::Patch, QuotaAvailability::SignedOut, Vec::new(), None)
    }
}
