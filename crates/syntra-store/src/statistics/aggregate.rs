use super::*;

fn add(slot: &mut Option<u64>, value: Option<u64>) {
    if let Some(v) = value {
        *slot = Some(slot.unwrap_or_default().saturating_add(v));
    }
}
pub(super) fn elapsed(e: &Entry) -> Option<u64> {
    let s = &e.summary;
    (s.started_ms > 0 && s.ended_ms >= s.started_ms).then(|| (s.ended_ms - s.started_ms) as u64)
}
pub(super) fn record(t: &mut Totals, e: &Entry) {
    t.turns += 1;
    t.completed += u64::from(e.status == "completed");
    t.failures += u64::from(e.status == "failed");
    t.outcomes += u64::from(matches!(e.status.as_str(), "completed" | "failed"));
    let s = &e.summary;
    add(&mut t.prompts, e.prompt.map(u64::from));
    if let Some(ms) = s.first_text_ms {
        t.first_ms = t.first_ms.saturating_add(ms);
        t.first_n += 1;
    }
    if let Some(ms) = elapsed(e) {
        t.timed += 1;
        t.milliseconds = t.milliseconds.saturating_add(ms)
    }
    if e.activity_known {
        add(&mut t.commands, Some(s.commands.into()));
        add(&mut t.files, s.files.map(u64::from));
        add(&mut t.added, Some(s.added));
        add(&mut t.removed, Some(s.removed));
        add(&mut t.agents, s.agents.map(u64::from));
        add(&mut t.tool_ms, s.tool_ms);
        add(&mut t.wait_ms, s.wait_ms);
        if let Some(fast) = s.fast {
            t.fast_known += 1;
            t.fast += u64::from(fast);
        }
    }
    if let Some(u) = s.usage.filter(|u| !u.partial) {
        let total = u.token_count();
        add(&mut t.tokens, total);
        add(&mut t.input, u.input);
        add(&mut t.output, u.output);
        add(&mut t.written, u.cache_write);
        add(&mut t.reasoning, u.reasoning);
        if let Some((input, cached)) = u.input.zip(u.cached_input).filter(|(i, c)| c <= i) {
            add(&mut t.cache_base, Some(input));
            add(&mut t.cached, Some(cached));
        }
        t.measured += u64::from(total.is_some());
    } else {
        t.partial += 1
    }
}

#[derive(Default)]
pub(super) struct Rollup {
    pub map: BTreeMap<String, Group>,
    samples: BTreeMap<String, Vec<u64>>,
    projects: BTreeMap<String, (HashSet<u64>, BTreeMap<String, u64>)>,
    spans: BTreeMap<i64, i64>,
    pub sessions: HashSet<u64>,
    pub incomplete: bool,
    n: usize,
}
impl Rollup {
    pub fn add(&mut self, model: String, e: &Entry, report: &mut Report, window: &dates::Window) {
        if self.map.len() < 2048 || self.map.contains_key(&model) {
            let group = self.map.entry(model.clone()).or_default();
            group.label.clone_from(&model);
            group.provider = e.provider.label().into();
            record(&mut group.totals, e);
            if let Some(ms) = elapsed(e).filter(|_| self.n < 1_000_000) {
                self.samples.entry(model).or_default().push(ms);
                self.n += 1;
            }
        } else {
            self.incomplete = true
        }
        let key = e.project.to_string();
        if self.projects.len() < 8192 || self.projects.contains_key(&key) {
            let project = report.projects.entry(key.clone()).or_default();
            record(&mut project.totals, e);
            let (sessions, models) = self.projects.entry(key).or_default();
            if self.sessions.len() < 200_000 || self.sessions.contains(&e.session) {
                sessions.insert(e.session);
                self.sessions.insert(e.session);
            } else {
                self.incomplete = true
            }
            if let Some(m) = e.summary.model.as_ref().filter(|m| models.len() < 128 || models.contains_key(*m)) {
                *models.entry(m.clone()).or_default() += 1;
            }
        } else {
            self.incomplete = true
        }
        let provider = report.providers.entry(e.provider.label().into()).or_default();
        record(&mut provider.totals, e);
        if elapsed(e).is_some() {
            let mut a = e.summary.started_ms.max(window.start);
            let mut b = e.summary.ended_ms.min(window.end);
            while let Some((&left, &right)) = self.spans.range(..=b).next_back() {
                if right < a {
                    break;
                }
                a = a.min(left);
                b = b.max(right);
                self.spans.remove(&left);
            }
            if self.spans.len() < 500_000 {
                self.spans.insert(a, b);
            } else {
                self.incomplete = true
            }
        }
    }
    pub fn finish(mut self, r: &mut Report) {
        for (k, mut times) in self.samples {
            if let Some(g) = self.map.get_mut(&k).filter(|g| g.totals.timed == times.len() as u64) {
                times.sort_unstable();
                let n = times.len();
                g.p50_ms = Some(times[(n - 1) / 2] + (times[n / 2] - times[(n - 1) / 2]) / 2);
                if n >= 20 {
                    g.p95_ms = times.get((n * 95).div_ceil(100) - 1).copied();
                }
            }
        }
        for (k, (sessions, models)) in self.projects {
            if let Some(g) = r.projects.get_mut(&k) {
                g.conversations = sessions.len();
                g.dominant = models.into_iter().max_by_key(|(_, n)| *n).map(|p| p.0).unwrap_or_default();
            }
        }
        r.wall_ms = self.spans.into_iter().map(|(a, b)| b.saturating_sub(a) as u64).sum();
        r.sessions = self.sessions.len();
        r.models = self.map;
        r.incomplete |= self.incomplete;
    }
}
