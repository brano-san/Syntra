use super::*;

const KEYS: [&str; 6] = ["inputTokens", "outputTokens", "cachedInputTokens", "cacheWriteInputTokens", "reasoningOutputTokens", "totalTokens"];

#[derive(Default)]
pub(super) struct Meter {
    seen: bool,
    totals: [Option<u64>; 6],
    counts: [Option<u64>; 6],
    partial: bool,
    recent: std::collections::VecDeque<[Option<u64>; 6]>,
}

impl Meter {
    pub fn begin(&mut self) {
        *self = Self { recent: std::mem::take(&mut self.recent), ..Self::default() };
    }

    pub fn remember(&mut self, usage: &Value) -> bool {
        let totals = KEYS.map(|key| usage["total"][key].as_u64());
        if totals[0].is_none() || totals[1].is_none() {
            return true;
        }
        if self.recent.contains(&totals) {
            return false;
        }
        if self.recent.len() == 32 {
            self.recent.pop_front();
        }
        self.recent.push_back(totals);
        true
    }

    pub fn observe(&mut self, usage: &Value) {
        if !self.remember(usage) {
            return;
        }
        let totals = KEYS.map(|key| usage["total"][key].as_u64());
        if !self.seen {
            self.counts = KEYS.map(|key| usage["last"][key].as_u64());
            self.seen = true;
        } else {
            for (index, (prior, current)) in self.totals.iter().copied().zip(totals).enumerate() {
                let Some(count) = self.counts[index] else { continue };
                let delta = prior.and_then(|base| current?.checked_sub(base));
                let Some(updated) = delta.and_then(|v| count.checked_add(v)) else {
                    self.partial |= index < 2;
                    self.counts[index] = None;
                    continue;
                };
                self.counts[index] = Some(updated);
            }
        }
        self.totals = totals;
    }

    pub fn result(&self) -> Option<TurnUsage> {
        let [input, output, cached_input, cache_write, reasoning, total] = self.counts;
        if input.is_none() && output.is_none() {
            return None;
        }
        let fits = |value: &u64| input.is_some_and(|n| *value <= n);
        let reasoning = reasoning.filter(|n| output.is_some_and(|o| *n <= o));
        let total = total.filter(|n| input.zip(output).is_none_or(|(i, o)| i.checked_add(o) == Some(*n)));
        let cached_input = cached_input.filter(fits);
        let cache_write = cache_write.filter(fits).filter(|n| cached_input.is_none_or(|cached| cached.checked_add(*n).is_some_and(|sum| fits(&sum))));
        Some(TurnUsage { input, output, cached_input, cache_write, reasoning, total, partial: self.partial || input.is_none() || output.is_none(), api_list_usd_micros: None })
    }
}
