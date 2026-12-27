use super::*;

const KEYS: [&str; 4] = ["inputTokens", "outputTokens", "cachedInputTokens", "cacheWriteInputTokens"];

#[derive(Default)]
pub(super) struct Meter {
    seen: bool,
    totals: [Option<u64>; 4],
    counts: [Option<u64>; 4],
    partial: bool,
}

impl Meter {
    pub fn observe(&mut self, usage: &Value) {
        let totals = KEYS.map(|key| usage["total"][key].as_u64());
        if !self.seen {
            self.counts = KEYS.map(|key| usage["last"][key].as_u64());
            self.seen = true;
        } else {
            for (index, (prior, current)) in self.totals.iter().copied().zip(totals).enumerate() {
                let Some(count) = self.counts[index] else { continue };
                let delta = prior.and_then(|base| current?.checked_sub(base));
                let Some(updated) = delta.and_then(|v| count.checked_add(v)) else {
                    self.partial = true;
                    self.counts[index] = None;
                    continue;
                };
                self.counts[index] = Some(updated);
            }
        }
        self.totals = totals;
    }

    pub fn result(&self) -> Option<TurnUsage> {
        let [input, output, cached_input, cache_write] = self.counts;
        if input.is_none() && output.is_none() {
            return None;
        }
        let fits = |value: &u64| input.is_some_and(|n| *value <= n);
        Some(TurnUsage { input, output, cached_input: cached_input.filter(fits), cache_write: cache_write.filter(fits), partial: self.partial || input.is_none() || output.is_none(), api_list_usd_micros: None })
    }
}
