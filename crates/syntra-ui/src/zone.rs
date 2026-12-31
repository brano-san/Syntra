use std::sync::Arc;

const STEP_MS: i64 = 14 * 86_400_000;
const PAST_STEPS: i64 = 4 * 26;
const FUTURE_STEPS: i64 = 27;
const PRECISION_MS: i64 = 60_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Zone {
    first: i64,
    changes: Arc<[(i64, i64)]>,
}

impl Zone {
    pub fn fixed(offset_ms: i64) -> Self {
        Self { first: offset_ms, changes: Arc::default() }
    }

    pub fn around(now_ms: i64, offset_ms: impl Fn(i64) -> i64) -> Self {
        let origin = now_ms.div_euclid(PRECISION_MS) * PRECISION_MS;
        let mut from = origin.saturating_sub(PAST_STEPS * STEP_MS);
        let first = offset_ms(from);
        let mut current = first;
        let mut changes = Vec::new();
        for _ in 0..PAST_STEPS + FUTURE_STEPS {
            let until = from.saturating_add(STEP_MS);
            let next = offset_ms(until);
            if next != current {
                let (mut before, mut after) = (from, until);
                while after - before > PRECISION_MS {
                    let middle = before + (after - before) / (2 * PRECISION_MS) * PRECISION_MS;
                    if offset_ms(middle) == current {
                        before = middle;
                    } else {
                        after = middle;
                    }
                }
                changes.push((after, next));
                current = next;
            }
            from = until;
        }
        Self { first, changes: changes.into() }
    }

    pub fn offset(&self, at_ms: i64) -> i64 {
        let index = self.changes.partition_point(|(from, _)| *from <= at_ms);
        index.checked_sub(1).map_or(self.first, |index| self.changes[index].1)
    }

    pub fn local(&self, at_ms: i64) -> i64 {
        at_ms.saturating_add(self.offset(at_ms))
    }
}

#[cfg(test)]
mod tests;
