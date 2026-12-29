use super::*;
use jiff::civil::Date;
pub(super) struct Window {
    pub start: i64,
    pub end: i64,
    pub prior: i64,
    pub prior_end: i64,
    pub interval: Interval,
    pub zone: TimeZone,
    pub from: Date,
    pub to: Date,
}
fn invalid(_: jiff::Error) -> Error {
    Error::InvalidData
}
pub(super) fn day(z: &Zoned) -> i64 {
    z.timestamp().as_millisecond()
}
pub(super) fn midnight(d: Date, tz: &TimeZone) -> Result<i64> {
    Ok(day(&d.to_zoned(tz.clone()).map_err(invalid)?))
}
pub(super) fn window(q: &Query, now: Zoned, earliest: i64) -> Result<Window> {
    let zone = now.time_zone().clone();
    let today = now.date();
    let shift = q.shift.clamp(-1000, 1000);
    let ms = day(&now);
    let past = Timestamp::from_millisecond(earliest.min(ms)).map_err(invalid)?.to_zoned(zone.clone()).date();
    let mut count = 1i64;
    let base = match &q.range {
        Range::Today | Range::Hours => today,
        Range::Yesterday => today.yesterday().map_err(invalid)?,
        Range::Week => {
            count = 7;
            today.checked_sub(i64::from(today.weekday().to_monday_zero_offset()).days()).map_err(invalid)?
        }
        Range::Month => today.first_of_month(),
        Range::Year => today.first_of_year(),
        Range::All => {
            count = today.duration_since(past).as_secs() / 86400 + 1;
            past
        }
        Range::Custom(a, b) => {
            let from = a.parse::<Date>().map_err(invalid)?;
            let to = b.parse::<Date>().map_err(invalid)?;
            if from > to {
                return Err(Error::InvalidData);
            }
            count = to.duration_since(from).as_secs() / 86400 + 1;
            if count > 36525 {
                return Err(Error::TooLarge);
            }
            from
        }
        r => {
            count = match r {
                Range::Seven => 7,
                Range::Thirty => 30,
                _ => 90,
            };
            today.checked_sub((count - 1).days()).map_err(invalid)?
        }
    };
    let boundary = |i: i32| -> Result<Date> {
        let n = i64::from(i);
        match q.range {
            Range::Month => base.checked_add(n.months()).map_err(invalid),
            Range::Year => base.checked_add(n.years()).map_err(invalid),
            _ => {
                let days = n * count;
                if days.abs() > 3_000_000 {
                    return Err(Error::InvalidData);
                }
                base.checked_add(days.days()).map_err(invalid)
            }
        }
    };
    let mut from = boundary(shift)?;
    let mut until = boundary(shift + 1)?;
    let (start, end, prior) = if q.range == Range::Hours {
        let end = ms + i64::from(shift) * 86_400_000;
        let date = |t| Timestamp::from_millisecond(t).map(|v| v.to_zoned(zone.clone()).date()).map_err(invalid);
        from = date(end - 86_400_000)?;
        until = date(end - 1)?.tomorrow().map_err(invalid)?;
        (end - 86_400_000, end, end - 172_800_000)
    } else {
        let a = midnight(from, &zone)?;
        let prev = if q.range == Range::All { a } else { midnight(boundary(shift - 1)?, &zone)? };
        (a, midnight(until, &zone)?, prev)
    };
    let prior_end = if ms >= start && ms < end { (prior + (ms - start)).min(start) } else { start };
    let days = until.duration_since(from).as_secs() / 86400;
    let interval = match q.interval {
        _ if days > 3650 => Interval::Month,
        Interval::Day | Interval::Hour if days > 500 => Interval::Week,
        Interval::Auto if days <= 1 || q.range == Range::Hours => Interval::Hour,
        Interval::Auto if days <= 96 => Interval::Day,
        Interval::Auto if days <= 370 => Interval::Week,
        Interval::Hour if days > 14 => Interval::Day,
        Interval::Auto => Interval::Month,
        i => i,
    };
    Ok(Window { start, end, prior, prior_end, interval, zone, from, to: until.yesterday().map_err(invalid)? })
}
impl Window {
    pub(super) fn buckets(&self) -> Result<Vec<(i64, String)>> {
        let mut result = Vec::new();
        let mut t = self.start;
        while t < self.end {
            if result.len() >= 1202 {
                return Err(Error::TooLarge);
            }
            let z = Timestamp::from_millisecond(t).map_err(invalid)?.to_zoned(self.zone.clone());
            let label = match self.interval {
                Interval::Hour => z.strftime("%m-%d %H:%M %:z").to_string(),
                Interval::Month => z.strftime("%Y-%m").to_string(),
                _ => z.date().to_string(),
            };
            result.push((t, label));
            t = match self.interval {
                Interval::Hour => t + 3600000,
                Interval::Month => midnight(z.date().first_of_month().checked_add(1.month()).map_err(invalid)?, &self.zone)?,
                Interval::Week => midnight(z.date().checked_add(7.days()).map_err(invalid)?, &self.zone)?,
                _ => midnight(z.date().tomorrow().map_err(invalid)?, &self.zone)?,
            };
        }
        Ok(result)
    }
}

pub(super) fn year(now: &Zoned, shift: i32) -> Result<(Date, Date)> {
    let edge = now.date().tomorrow().map_err(invalid)?;
    let end = shift.clamp(-999, 0);
    Ok((edge.checked_add((end - 1).years()).map_err(invalid)?, edge.checked_add(end.years()).map_err(invalid)?))
}
