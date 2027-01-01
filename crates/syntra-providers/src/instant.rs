pub(crate) fn iso_ms(s: &str) -> Option<i64> {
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
