// SPDX-License-Identifier: GPL-3.0-only
//! "On this day" (OnThisDay.kt, PhotoInfo.kt): photos and videos taken on today's date in earlier
//! years. The day that counts is the day where the photo was taken: the camera's own clock (EXIF
//! DateTimeOriginal), else the file's time shifted by the EXIF offset, else the phone's time zone.
//! Photos from 29 February show on 28 February in other years. Dates read from the files are kept
//! in memory only and forgotten when the app locks.

use std::collections::HashMap;
use std::sync::Mutex;

use gtk::glib;

use crate::media::library::MediaItem;
use crate::media::meta;

pub type Day = (i32, u32, u32);

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// "2024:02:29 23:30:00" -> that date; None when missing or not a real date.
pub fn parse_exif_day(s: Option<&str>) -> Option<Day> {
    let t = s?.trim();
    if t.len() < 19 || t.starts_with("0000") {
        return None;
    }
    let y: i32 = t.get(0..4)?.parse().ok()?;
    let m: u32 = t.get(5..7)?.parse().ok()?;
    let d: u32 = t.get(8..10)?.parse().ok()?;
    let days = [31, if is_leap(y) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&m) || d < 1 || d > days[m as usize - 1] {
        return None;
    }
    Some((y, m, d))
}

fn day_in(ms: i64, tz: &glib::TimeZone) -> Day {
    glib::DateTime::from_unix_utc(ms.div_euclid(1000)).ok().and_then(|d| d.to_timezone(tz).ok()).map(|d| (d.year(), d.month() as u32, d.day_of_month() as u32)).unwrap_or((1970, 1, 1))
}

pub fn local_date(taken_ms: i64, exif_dt: Option<&str>, exif_offset: Option<&str>, zone: &glib::TimeZone) -> Day {
    if let Some(d) = parse_exif_day(exif_dt) {
        return d;
    }
    if let Some(tz) = exif_offset.and_then(|o| {
        let o = o.trim();
        (o.len() == 6 && (o.starts_with('+') || o.starts_with('-'))).then(|| glib::TimeZone::from_identifier(Some(o))).flatten()
    }) {
        return day_in(taken_ms, &tz);
    }
    day_in(taken_ms, zone)
}

/// [day] is today's date in an earlier year (29 February counts as 28 February in other years).
pub fn matches(day: Day, today: Day) -> bool {
    if day.0 >= today.0 {
        return false;
    }
    if day.1 == today.1 && day.2 == today.2 {
        return true;
    }
    day.1 == 2 && day.2 == 29 && today.1 == 2 && today.2 == 28 && !is_leap(today.0)
}

fn shift(d: Day, by: i64) -> Day {
    let g = glib::DateTime::new(&glib::TimeZone::utc(), d.0, d.1 as i32, d.2 as i32, 12, 0, 0.0).ok().and_then(|x| x.add_days(by as i32).ok());
    g.map(|x| (x.year(), x.month() as u32, x.day_of_month() as u32)).unwrap_or(d)
}

/// Cheap first pass on the file's time: any time zone is within a day of the phone's.
pub fn might_match(taken_ms: i64, today: Day, zone: &glib::TimeZone) -> bool {
    let d = day_in(taken_ms, zone);
    matches(d, today) || matches(shift(d, -1), today) || matches(shift(d, 1), today)
}

pub fn years_ago(day: Day, today: Day) -> i32 {
    today.0 - day.0
}

pub fn today() -> Day {
    glib::DateTime::now_local().map(|d| (d.year(), d.month() as u32, d.day_of_month() as u32)).unwrap_or((1970, 1, 1))
}

static DAYS: Mutex<Option<HashMap<u64, (i64, Day)>>> = Mutex::new(None);

fn stamp(i: &MediaItem) -> i64 {
    i.date.wrapping_mul(31).wrapping_add(i.size as i64)
}

fn local_day(i: &MediaItem, zone: &glib::TimeZone) -> Day {
    if let Some((s, d)) = DAYS.lock().unwrap().as_ref().and_then(|m| m.get(&i.id).copied()) {
        if s == stamp(i) {
            return d;
        }
    }
    let ex = if i.is_video() { None } else { meta::read_exif(&i.path) };
    let d = local_date(i.date, ex.as_ref().and_then(|e| e.date_time_original.as_deref()), ex.as_ref().and_then(|e| e.offset_time.as_deref()), zone);
    DAYS.lock().unwrap().get_or_insert_with(HashMap::new).insert(i.id, (stamp(i), d));
    d
}

/// Today's memories, newest year first (and in time order within a year). Call off the main thread.
pub fn select(items: &[MediaItem], today: Day) -> Vec<(MediaItem, Day)> {
    let zone = glib::TimeZone::local();
    let mut v: Vec<(MediaItem, Day)> = items.iter().filter(|i| might_match(i.date, today, &zone)).map(|i| (i.clone(), local_day(i, &zone))).filter(|(_, d)| matches(*d, today)).collect();
    v.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.date.cmp(&b.0.date)));
    v
}

/// Forgets every date read (the app locked).
pub fn clear() {
    *DAYS.lock().unwrap() = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days() {
        assert!(matches((2020, 6, 1), (2026, 6, 1)));
        assert!(!matches((2026, 6, 1), (2026, 6, 1)));
        assert!(matches((2024, 2, 29), (2026, 2, 28)));
        assert!(!matches((2024, 2, 29), (2028, 2, 28)));
        assert_eq!(parse_exif_day(Some("2023:02:29 10:00:00")), None);
        assert_eq!(parse_exif_day(Some("2024:02:29 23:30:00")), Some((2024, 2, 29)));
        // 2024-06-01 03:30 UTC was 31 May in New York.
        let ms = 1_717_212_600_000;
        assert_eq!(local_date(ms, None, Some("-04:00"), &glib::TimeZone::utc()), (2024, 5, 31));
        assert_eq!(local_date(ms, None, None, &glib::TimeZone::utc()), (2024, 6, 1));
        assert_eq!(local_date(ms, Some("2024:05:30 22:00:00"), None, &glib::TimeZone::utc()), (2024, 5, 30));
    }
}
