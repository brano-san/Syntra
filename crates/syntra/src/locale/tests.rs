use super::*;
use syntra_ui::zone::Zone;

const HOUR: i64 = 3_600_000;

#[cfg(windows)]
#[test]
fn daylight_saving_follows_the_timestamp_and_not_the_current_season() {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::TIME_ZONE_INFORMATION;
    let change = |month, week| SYSTEMTIME { wMonth: month, wDay: week, wHour: 2, ..Default::default() };
    let new_york = TIME_ZONE_INFORMATION { Bias: 300, StandardDate: change(11, 1), DaylightDate: change(3, 2), DaylightBias: -60, ..Default::default() };
    let now = 1_772_730_000_000;
    let reset = 1_773_147_600_000;
    let zone = Zone::around(now, |at| offset_in(Some(&new_york), at));
    assert_eq!(zone.offset(now), -5 * HOUR);
    assert_eq!(zone.offset(reset), -4 * HOUR);
    assert_eq!(zone.offset(1_772_953_199_999), -5 * HOUR);
    assert_eq!(zone.offset(1_772_953_200_000), -4 * HOUR);
}

#[cfg(target_os = "linux")]
#[test]
fn offsets_match_the_system_rules_in_both_seasons() {
    for seconds in [1_772_730_000_i64, 1_773_147_600, 1_784_000_000] {
        let output = std::process::Command::new("date").args(["-d", &format!("@{seconds}"), "+%z"]).output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        let (sign, digits) = text.trim().split_at(1);
        let digits: i64 = digits.parse().unwrap();
        let expected = (digits / 100 * 60 + digits % 100) * 60_000 * if sign == "-" { -1 } else { 1 };
        assert_eq!(utc_offset_ms(seconds * 1000), expected);
    }
}

#[test]
fn a_table_agrees_with_the_system_zone_around_now() {
    let now = 1_772_730_000_000;
    let zone = Zone::around(now, utc_offset_ms);
    for day in -365..365 {
        let at = now + day * 24 * HOUR;
        assert_eq!(zone.offset(at), utc_offset_ms(at), "{day}");
    }
}
