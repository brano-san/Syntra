use std::time::Duration;

pub(crate) fn live_ms(now: i64, started: i64) -> Option<u64> {
    u64::try_from(now.saturating_sub(started)).ok().filter(|ms| *ms < 365 * 86_400_000)
}

pub(crate) fn elapsed(ms: u64, ru: bool) -> String {
    let [d, h, m, s] = if ru { [" д", " ч", " мин", " с"] } else { ["d", "h", "m", "s"] };
    let seconds = ms / 1000;
    let (a, first, b, second) = match seconds {
        0..=59 => return format!("{seconds}{s}"),
        60..=3599 => (seconds / 60, m, seconds % 60, s),
        3600..=86399 => (seconds / 3600, h, seconds / 60 % 60, m),
        _ => (seconds / 86400, d, seconds / 3600 % 24, h),
    };
    if b == 0 {
        format!("{a}{first}")
    } else {
        format!("{a}{first} {b}{second}")
    }
}

pub(crate) fn working<B: syntra_gfx::text::TextBackend>(ui: &mut crate::ui::Ui<'_, B>) -> syntra_gfx::render::Color {
    if ui.animate {
        ui.animate();
        ui.palette.blue.alpha(pulse(Duration::from_millis(ui.now_ms.rem_euclid(1600) as u64)))
    } else {
        ui.palette.blue
    }
}

pub(crate) fn pulse(elapsed: Duration) -> u8 {
    let phase = (elapsed.as_secs_f64() % 1.6) * std::f64::consts::TAU / 1.6;
    ((0.65 + 0.35 * phase.cos()) * 255.).round() as u8
}
