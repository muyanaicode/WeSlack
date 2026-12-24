//! 确定性中英文相对/绝对时间解析与免打扰时段计算（锚定消息发生时刻 `anchor_ts`）。
//! 零外部新依赖，生产代码错误一律显式安全兜底。

use chrono::{DateTime, Datelike, Duration, FixedOffset, Local, LocalResult, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemporalSpan {
    pub due_at_ts: i64,
    pub remind_at_ts: i64,
    pub label: String,
}

fn local_dt_from_ts(ts: i64) -> DateTime<Local> {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Local::now)
}

fn local_date_time_ts(date: NaiveDate, hour: u32, minute: u32) -> i64 {
    let time = NaiveTime::from_hms_opt(hour.min(23), minute.min(59), 0)
        .unwrap_or_else(|| NaiveTime::from_hms_opt(9, 0, 0).unwrap_or(NaiveTime::MIN));
    let naive = date.and_time(time);
    Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| Local.from_local_datetime(&naive).latest())
        .map(|dt| dt.timestamp())
        .unwrap_or_else(|| Local::now().timestamp())
}

fn parse_cn_weekday(ch: char) -> Option<u32> {
    match ch {
        '一' => Some(0),
        '二' => Some(1),
        '三' => Some(2),
        '四' => Some(3),
        '五' => Some(4),
        '六' => Some(5),
        '日' | '天' => Some(6),
        _ => None,
    }
}

fn parse_clock_hint(text: &str) -> Option<(u32, u32)> {
    static HHMM_RE: OnceLock<Regex> = OnceLock::new();
    static CN_TIME_RE: OnceLock<Regex> = OnceLock::new();

    let hhmm = HHMM_RE.get_or_init(|| {
        Regex::new(r"(?i)(上午|早上|早|下午|傍晚|晚上|今晚|明早)?\s*(\d{1,2})[:：](\d{2})")
            .unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
    });
    if let Some(cap) = hhmm.captures(text) {
        let period = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let mut h: u32 = cap.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(9);
        let m: u32 = cap.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        if matches!(period, "下午" | "傍晚" | "晚上" | "今晚") && h < 12 {
            h += 12;
        }
        if h <= 23 && m <= 59 {
            return Some((h, m));
        }
    }

    let cn_time = CN_TIME_RE.get_or_init(|| {
        Regex::new(r"(上午|早上|早|中午|下午|傍晚|晚上|今晚|明早)?\s*(\d{1,2})\s*点(?:\s*(\d{1,2})\s*分?|半)?")
            .unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
    });
    if let Some(cap) = cn_time.captures(text) {
        let period = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let mut h: u32 = cap.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(9);
        let full = cap.get(0).map(|m| m.as_str()).unwrap_or("");
        let m: u32 = if full.contains('半') {
            30
        } else {
            cap.get(3).and_then(|v| v.as_str().parse().ok()).unwrap_or(0)
        };
        if matches!(period, "下午" | "傍晚" | "晚上" | "今晚") && h < 12 {
            h += 12;
        } else if period == "中午" && h < 11 {
            h += 12;
        }
        if h <= 23 && m <= 59 {
            return Some((h, m));
        }
    }

    if text.contains("下班前") {
        return Some((17, 0));
    }
    if text.contains("一早") || text.contains("明早") || text.contains("早上") {
        return Some((9, 15));
    }
    if text.contains("上午") {
        return Some((10, 0));
    }
    if text.contains("中午") {
        return Some((12, 0));
    }
    if text.contains("下午") {
        return Some((15, 0));
    }
    if text.contains("晚上") || text.contains("今晚") {
        return Some((20, 0));
    }
    None
}

/// 解析中英文相对/绝对时间表达，返回标准化截止时刻与提前提醒时刻（锚定 `anchor_ts`）。
pub fn parse_temporal_expression(text: &str, anchor_ts: i64) -> Option<TemporalSpan> {
    static REL_MIN_RE: OnceLock<Regex> = OnceLock::new();
    static REL_HOUR_RE: OnceLock<Regex> = OnceLock::new();
    static REL_DAY_RE: OnceLock<Regex> = OnceLock::new();
    static EN_REL_RE: OnceLock<Regex> = OnceLock::new();
    static MONTH_DAY_RE: OnceLock<Regex> = OnceLock::new();
    static DAY_ONLY_RE: OnceLock<Regex> = OnceLock::new();
    static WEEKDAY_RE: OnceLock<Regex> = OnceLock::new();

    let anchor_dt = local_dt_from_ts(anchor_ts);
    let anchor_date = anchor_dt.date_naive();

    // 1. 相对分钟/半小时/小时/天
    if text.contains("半小时后") || text.contains("半小时内") {
        let due = anchor_ts + 1800;
        return Some(TemporalSpan {
            due_at_ts: due,
            remind_at_ts: due,
            label: "半小时内".to_string(),
        });
    }

    let rel_min = REL_MIN_RE.get_or_init(|| {
        Regex::new(r"(\d{1,3})\s*分钟(?:后|内)").unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
    });
    if let Some(cap) = rel_min.captures(text) {
        if let Some(mins) = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) {
            let mins = mins.clamp(1, 1440);
            let due = anchor_ts + mins * 60;
            return Some(TemporalSpan {
                due_at_ts: due,
                remind_at_ts: due,
                label: format!("{} 分钟后", mins),
            });
        }
    }

    let rel_hour = REL_HOUR_RE.get_or_init(|| {
        Regex::new(r"(\d{1,2})\s*(?:个)?小时(?:后|内)").unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
    });
    if let Some(cap) = rel_hour.captures(text) {
        if let Some(hrs) = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) {
            let hrs = hrs.clamp(1, 168);
            let due = anchor_ts + hrs * 3600;
            return Some(TemporalSpan {
                due_at_ts: due,
                remind_at_ts: due,
                label: format!("{} 小时后", hrs),
            });
        }
    }

    let rel_day = REL_DAY_RE.get_or_init(|| {
        Regex::new(r"(\d{1,2})\s*天(?:后|内)").unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
    });
    if let Some(cap) = rel_day.captures(text) {
        if let Some(days) = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) {
            let days = days.clamp(1, 90);
            let target_date = anchor_date + Duration::days(days);
            let (h, m) = parse_clock_hint(text).unwrap_or((10, 0));
            let due = local_date_time_ts(target_date, h, m);
            return Some(TemporalSpan {
                due_at_ts: due,
                remind_at_ts: due,
                label: format!("{} 天后 {:02}:{:02}", days, h, m),
            });
        }
    }

    let en_rel = EN_REL_RE.get_or_init(|| {
        Regex::new(r"(?i)\bin\s+(\d{1,3})\s*(m|min|mins|minute|minutes|h|hr|hrs|hour|hours|d|day|days)\b")
            .unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
    });
    if let Some(cap) = en_rel.captures(text) {
        if let Some(val) = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) {
            let unit = cap.get(2).map(|m| m.as_str().to_lowercase()).unwrap_or_default();
            let secs = if unit.starts_with('m') {
                val.clamp(1, 1440) * 60
            } else if unit.starts_with('h') {
                val.clamp(1, 168) * 3600
            } else {
                val.clamp(1, 90) * 86400
            };
            let due = anchor_ts + secs;
            return Some(TemporalSpan {
                due_at_ts: due,
                remind_at_ts: due,
                label: cap.get(0).map(|m| m.as_str().to_string()).unwrap_or_else(|| "定时提醒".into()),
            });
        }
    }

    // 2. 月日明确日期（如 12月10日）
    let month_day = MONTH_DAY_RE.get_or_init(|| {
        Regex::new(r"(\d{1,2})月(\d{1,2})[日号]").unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
    });
    if let Some(cap) = month_day.captures(text) {
        let month: u32 = cap.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let day: u32 = cap.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        if (1..=12).contains(&month) && (1..=31).contains(&day) {
            let mut year = anchor_date.year();
            if let Some(mut d) = NaiveDate::from_ymd_opt(year, month, day) {
                if d < anchor_date {
                    year += 1;
                    if let Some(next_y) = NaiveDate::from_ymd_opt(year, month, day) {
                        d = next_y;
                    }
                }
                let (h, m) = parse_clock_hint(text).unwrap_or((10, 0));
                let due = local_date_time_ts(d, h, m);
                let remind = if text.contains('前') && due - 3600 > anchor_ts {
                    due - 3600
                } else {
                    due
                };
                return Some(TemporalSpan {
                    due_at_ts: due,
                    remind_at_ts: remind,
                    label: format!("{}月{}日 {:02}:{:02}", month, day, h, m),
                });
            }
        }
    }

    // 2.5 纯日号（如 19号、20号），默认当前月份
    let day_only = DAY_ONLY_RE.get_or_init(|| {
        Regex::new(r"(\d{1,2})[日号]").unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
    });
    if let Some(cap) = day_only.captures(text) {
        let day: u32 = cap.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        if (1..=31).contains(&day) {
            let mut year = anchor_date.year();
            let mut month = anchor_date.month();
            let mut d = NaiveDate::from_ymd_opt(year, month, day);
            if d.map(|d| d < anchor_date).unwrap_or(false) {
                // 如果当前月该日已过，推至下月
                if month == 12 {
                    year += 1;
                    month = 1;
                } else {
                    month += 1;
                }
                d = NaiveDate::from_ymd_opt(year, month, day);
            }
            if let Some(d) = d {
                let (h, m) = parse_clock_hint(text).unwrap_or((10, 0));
                let due = local_date_time_ts(d, h, m);
                let remind = if text.contains('前') && due - 3600 > anchor_ts {
                    due - 3600
                } else {
                    due
                };
                return Some(TemporalSpan {
                    due_at_ts: due,
                    remind_at_ts: remind,
                    label: format!("{}月{}日 {:02}:{:02}", month, day, h, m),
                });
            }
        }
    }

    // 3. 相对日期（今天/明天/后天/本周X/下周X/周X）
    let clock = parse_clock_hint(text);
    if text.contains("明天") || text.contains("明早") || text.to_lowercase().contains("tomorrow") {
        let target_date = anchor_date + Duration::days(1);
        let (h, m) = clock.unwrap_or_else(|| if text.contains("明早") { (9, 15) } else { (10, 0) });
        let due = local_date_time_ts(target_date, h, m);
        return Some(TemporalSpan {
            due_at_ts: due,
            remind_at_ts: due,
            label: format!("明天 {:02}:{:02}", h, m),
        });
    }
    if text.contains("后天") {
        let target_date = anchor_date + Duration::days(2);
        let (h, m) = clock.unwrap_or((10, 0));
        let due = local_date_time_ts(target_date, h, m);
        return Some(TemporalSpan {
            due_at_ts: due,
            remind_at_ts: due,
            label: format!("后天 {:02}:{:02}", h, m),
        });
    }

    let weekday_re = WEEKDAY_RE.get_or_init(|| {
        Regex::new(r"(本周|下周)?周([一二三四五六日天])(前)?")
            .unwrap_or_else(|_| Regex::new("$^").unwrap_or_else(|_| unreachable!()))
    });
    if let Some(cap) = weekday_re.captures(text) {
        let prefix = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let day_ch = cap.get(2).and_then(|m| m.as_str().chars().next()).unwrap_or('五');
        let is_before = cap.get(3).is_some();
        if let Some(target_wd) = parse_cn_weekday(day_ch) {
            let cur_wd = anchor_date.weekday().num_days_from_monday();
            let mut delta = target_wd as i64 - cur_wd as i64;
            if prefix == "下周" {
                delta += 7;
            } else if delta < 0 {
                delta += 7;
            }
            let target_date = anchor_date + Duration::days(delta);
            let (h, m) = clock.unwrap_or_else(|| if is_before { (15, 0) } else if prefix == "下周" { (9, 30) } else { (15, 0) });
            let due = local_date_time_ts(target_date, h, m);
            let remind = if is_before && due - 3600 > anchor_ts {
                due - 3600
            } else {
                due
            };
            return Some(TemporalSpan {
                due_at_ts: due,
                remind_at_ts: remind,
                label: format!("{}周{}{}", prefix, day_ch, if is_before { "前" } else { "" }),
            });
        }
    }

    if text.contains("今天") || text.contains("今晚") || text.contains("下班前") || clock.is_some() {
        let (h, m) = clock.unwrap_or_else(|| {
            if anchor_dt.hour() >= 17 {
                (20, 0)
            } else {
                (17, 0)
            }
        });
        let mut due = local_date_time_ts(anchor_date, h, m);
        if due <= anchor_ts && !text.contains("今天") && !text.contains("今晚") {
            due = local_date_time_ts(anchor_date + Duration::days(1), h, m);
        }
        let remind = if text.contains('前') && due - 1800 > anchor_ts {
            due - 1800
        } else {
            due
        };
        return Some(TemporalSpan {
            due_at_ts: due,
            remind_at_ts: remind,
            label: format!("今天 {:02}:{:02}", h, m),
        });
    }

    None
}

/// 根据推迟预设计算下一次提醒时间戳。
pub fn compute_snooze_until(now_ts: i64, preset: &str) -> i64 {
    match preset {
        "15m" => now_ts + 15 * 60,
        "30m" => now_ts + 30 * 60,
        "1h" => now_ts + 3600,
        "3h" => now_ts + 3 * 3600,
        "tomorrow_morning" => {
            let tomorrow = local_dt_from_ts(now_ts).date_naive() + Duration::days(1);
            local_date_time_ts(tomorrow, 9, 0)
        }
        _ => now_ts + 30 * 60,
    }
}

fn parse_hhmm_minutes(hhmm: &str) -> Option<u32> {
    let mut parts = hhmm.trim().split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    if h <= 23 && m <= 59 {
        Some(h * 60 + m)
    } else {
        None
    }
}

/// 判断给定时间戳是否落在免打扰时段内（支持跨午夜区间，如 22:30–08:30）。
pub fn is_within_quiet_hours(now_ts: i64, start_hhmm: &str, end_hhmm: &str) -> bool {
    let (Some(start_m), Some(end_m)) = (parse_hhmm_minutes(start_hhmm), parse_hhmm_minutes(end_hhmm)) else {
        return false;
    };
    if start_m == end_m {
        return false;
    }
    let dt = local_dt_from_ts(now_ts);
    let cur = dt.hour() * 60 + dt.minute();
    if start_m > end_m {
        cur >= start_m || cur < end_m
    } else {
        cur >= start_m && cur < end_m
    }
}

/// 判断当前时间是否已过某个每日例行时刻（用于晨报/晚报及休眠补发窗口判定）。
pub fn is_in_daily_brief_window(now_ts: i64, target_hhmm: &str, window_minutes: u32) -> bool {
    let Some(target_m) = parse_hhmm_minutes(target_hhmm) else {
        return false;
    };
    let dt = local_dt_from_ts(now_ts);
    let cur = dt.hour() * 60 + dt.minute();
    cur >= target_m && cur <= (target_m + window_minutes).min(24 * 60 - 1)
}

pub fn local_calendar_date(ts: i64) -> String {
    local_dt_from_ts(ts).format("%Y-%m-%d").to_string()
}

fn fixed_offset_opt(tz_offset_secs: Option<i32>) -> Option<FixedOffset> {
    tz_offset_secs.and_then(|secs| {
        if (-86_399..=86_399).contains(&secs) {
            FixedOffset::east_opt(secs)
        } else {
            None
        }
    })
}

fn ts_to_naive_date_in_tz(ts: i64, tz_offset_secs: Option<i32>) -> NaiveDate {
    if let Some(offset) = fixed_offset_opt(tz_offset_secs) {
        if let Some(dt) = offset.timestamp_opt(ts, 0).single() {
            return dt.date_naive();
        }
    }
    local_dt_from_ts(ts).date_naive()
}

fn resolve_local_datetime_in_tz(
    date: NaiveDate,
    hour: u32,
    minute: u32,
    tz_offset_secs: Option<i32>,
) -> i64 {
    let time = NaiveTime::from_hms_opt(hour.min(23), minute.min(59), 0).unwrap_or(NaiveTime::MIN);
    let naive = date.and_time(time);
    if let Some(offset) = fixed_offset_opt(tz_offset_secs) {
        return match offset.from_local_datetime(&naive) {
            LocalResult::Single(dt) => dt.timestamp(),
            LocalResult::Ambiguous(early, _) => early.timestamp(),
            LocalResult::None => offset
                .from_utc_datetime(&naive)
                .timestamp()
                .saturating_sub(i64::from(offset.local_minus_utc())),
        };
    }
    match Local.from_local_datetime(&naive) {
        LocalResult::Single(dt) => dt.timestamp(),
        LocalResult::Ambiguous(early, _) => early.timestamp(),
        LocalResult::None => {
            // DST spring-forward gap: step forward up to 3h to the first valid local instant.
            for extra_min in 1..=180_i64 {
                let candidate = naive + Duration::minutes(extra_min);
                match Local.from_local_datetime(&candidate) {
                    LocalResult::Single(dt) => return dt.timestamp(),
                    LocalResult::Ambiguous(early, _) => return early.timestamp(),
                    LocalResult::None => continue,
                }
            }
            Utc.from_utc_datetime(&naive).timestamp()
        }
    }
}

fn format_hhmm_in_tz(ts: i64, tz_offset_secs: Option<i32>) -> String {
    if let Some(offset) = fixed_offset_opt(tz_offset_secs) {
        if let Some(dt) = offset.timestamp_opt(ts, 0).single() {
            return format!("{:02}:{:02}", dt.hour(), dt.minute());
        }
    }
    let dt = local_dt_from_ts(ts);
    format!("{:02}:{:02}", dt.hour(), dt.minute())
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn shift_year_month(year: i32, month: u32, delta_months: i32) -> (i32, u32) {
    let total = year * 12 + (month.saturating_sub(1) as i32) + delta_months;
    let new_year = total.div_euclid(12);
    let new_month = (total.rem_euclid(12) as u32) + 1;
    (new_year, new_month)
}

fn clamp_date_to_month(year: i32, month: u32, day: u32) -> NaiveDate {
    let clamped_day = day.clamp(1, days_in_month(year, month));
    NaiveDate::from_ymd_opt(year, month, clamped_day)
        .or_else(|| NaiveDate::from_ymd_opt(year, month, 1))
        .unwrap_or(NaiveDate::MIN)
}

/// 返回指定本地日期的半开时间戳区间 `[start_ts, end_ts)`，兼容固定时区偏移与 DST 跳变。
pub fn local_day_bounds_ts(date: NaiveDate, tz_offset_secs: Option<i32>) -> (i64, i64) {
    let start_ts = resolve_local_datetime_in_tz(date, 0, 0, tz_offset_secs);
    let next_date = date.succ_opt().unwrap_or(date);
    let raw_end = resolve_local_datetime_in_tz(next_date, 0, 0, tz_offset_secs);
    let end_ts = if raw_end > start_ts {
        raw_end
    } else {
        start_ts.saturating_add(86_400)
    };
    (start_ts, end_ts)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonthLandmarks {
    pub month_start_ts: i64,
    pub month_end_ts: i64,
    pub prev_month_start_ts: i64,
    pub prev_month_end_ts: i64,
}

/// 计算本月与上月的关键时间边界（月末自动夹紧，例如 3 月 31 日对应上月末 2 月 28/29 日）。
pub fn month_landmarks_ts(now_ts: i64, tz_offset_secs: Option<i32>) -> MonthLandmarks {
    let today = ts_to_naive_date_in_tz(now_ts, tz_offset_secs);
    let (cur_y, cur_m) = (today.year(), today.month());
    let (next_y, next_m) = shift_year_month(cur_y, cur_m, 1);
    let (prev_y, prev_m) = shift_year_month(cur_y, cur_m, -1);

    let month_first = NaiveDate::from_ymd_opt(cur_y, cur_m, 1).unwrap_or(today);
    let next_first = NaiveDate::from_ymd_opt(next_y, next_m, 1).unwrap_or(today);
    let prev_first = NaiveDate::from_ymd_opt(prev_y, prev_m, 1).unwrap_or(today);
    let prev_clamped_last = clamp_date_to_month(prev_y, prev_m, today.day());

    let month_start_ts = local_day_bounds_ts(month_first, tz_offset_secs).0;
    let month_end_ts = local_day_bounds_ts(next_first, tz_offset_secs).0;
    let prev_month_start_ts = local_day_bounds_ts(prev_first, tz_offset_secs).0;
    let prev_month_end_ts = if today.day() >= days_in_month(cur_y, cur_m) {
        // 月末对齐上月最后一日的结束边界（3 月 31 日 -> 2 月 28/29 日 24:00 == 3 月 1 日 00:00）
        local_day_bounds_ts(prev_clamped_last, tz_offset_secs).1
    } else {
        local_day_bounds_ts(month_first, tz_offset_secs).0
    };

    MonthLandmarks {
        month_start_ts,
        month_end_ts,
        prev_month_start_ts,
        prev_month_end_ts,
    }
}

/// 在给定日期基础上加减工作日（跳过周六、周日及 `holidays`），循环严格上限 366 天防死循环。
pub fn add_business_days(date: NaiveDate, n: i32, holidays: &[NaiveDate]) -> NaiveDate {
    if n == 0 {
        return date;
    }
    let step = if n > 0 { 1_i64 } else { -1_i64 };
    let mut remaining = n.unsigned_abs();
    let mut cur = date;
    for _ in 0..366 {
        let next = cur + Duration::days(step);
        if next == cur {
            break;
        }
        cur = next;
        let is_weekend = matches!(cur.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun);
        if !is_weekend && !holidays.contains(&cur) {
            remaining = remaining.saturating_sub(1);
            if remaining == 0 {
                break;
            }
        }
    }
    cur
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComparePeriodPair {
    pub label: String,
    pub current_start_ts: i64,
    pub current_end_ts: i64,
    pub current_label: String,
    pub previous_start_ts: i64,
    pub previous_end_ts: i64,
    pub previous_label: String,
}

/// 解析对比周期表达：支持 `今天/昨天`、`本周/上周`、`本月/上月`、`近N天`、`YYYY-MM-DD前后N天`。
pub fn resolve_compare_periods(
    query: &str,
    now_ts: i64,
    tz_offset_secs: Option<i32>,
) -> Option<ComparePeriodPair> {
    static AROUND_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static LAST_DAYS_RE: OnceLock<Option<Regex>> = OnceLock::new();

    let text = query.trim();
    if text.is_empty() {
        return None;
    }
    let today = ts_to_naive_date_in_tz(now_ts, tz_offset_secs);

    let around_re = AROUND_RE
        .get_or_init(|| Regex::new(r"(\d{4})-(\d{2})-(\d{2})\s*前后\s*(\d{1,3})\s*天").ok());
    if let Some(re) = around_re.as_ref() {
        if let Some(cap) = re.captures(text) {
            let y = cap.get(1).and_then(|m| m.as_str().parse::<i32>().ok())?;
            let m = cap.get(2).and_then(|m| m.as_str().parse::<u32>().ok())?;
            let d = cap.get(3).and_then(|m| m.as_str().parse::<u32>().ok())?;
            let n = cap
                .get(4)
                .and_then(|m| m.as_str().parse::<i64>().ok())?
                .clamp(1, 180);
            let anchor = NaiveDate::from_ymd_opt(y, m, d)?;
            let prev_start_d = anchor - Duration::days(n);
            let cur_end_d = anchor + Duration::days(n);
            return Some(ComparePeriodPair {
                label: format!("{}前后{}天", anchor.format("%Y-%m-%d"), n),
                current_start_ts: local_day_bounds_ts(anchor, tz_offset_secs).0,
                current_end_ts: local_day_bounds_ts(cur_end_d, tz_offset_secs).0,
                current_label: format!("{}后{}天", anchor.format("%Y-%m-%d"), n),
                previous_start_ts: local_day_bounds_ts(prev_start_d, tz_offset_secs).0,
                previous_end_ts: local_day_bounds_ts(anchor, tz_offset_secs).0,
                previous_label: format!("{}前{}天", anchor.format("%Y-%m-%d"), n),
            });
        }
    }

    let last_days_re = LAST_DAYS_RE.get_or_init(|| Regex::new(r"近\s*(\d{1,3})\s*天").ok());
    if let Some(re) = last_days_re.as_ref() {
        if let Some(cap) = re.captures(text) {
            let n = cap
                .get(1)
                .and_then(|m| m.as_str().parse::<i64>().ok())?
                .clamp(1, 365);
            let cur_start_d = today - Duration::days(n - 1);
            let prev_start_d = cur_start_d - Duration::days(n);
            return Some(ComparePeriodPair {
                label: format!("近{}天对比上{}天", n, n),
                current_start_ts: local_day_bounds_ts(cur_start_d, tz_offset_secs).0,
                current_end_ts: local_day_bounds_ts(today, tz_offset_secs).1,
                current_label: format!("近{}天", n),
                previous_start_ts: local_day_bounds_ts(prev_start_d, tz_offset_secs).0,
                previous_end_ts: local_day_bounds_ts(cur_start_d, tz_offset_secs).0,
                previous_label: format!("上{}天", n),
            });
        }
    }

    if text.contains("昨天") || text.contains("昨日") {
        let yesterday = today - Duration::days(1);
        let day_before = today - Duration::days(2);
        return Some(ComparePeriodPair {
            label: "昨天对比前天".to_string(),
            current_start_ts: local_day_bounds_ts(yesterday, tz_offset_secs).0,
            current_end_ts: local_day_bounds_ts(yesterday, tz_offset_secs).1,
            current_label: "昨天".to_string(),
            previous_start_ts: local_day_bounds_ts(day_before, tz_offset_secs).0,
            previous_end_ts: local_day_bounds_ts(day_before, tz_offset_secs).1,
            previous_label: "前天".to_string(),
        });
    }

    if text.contains("今天") || text.contains("今日") {
        let yesterday = today - Duration::days(1);
        return Some(ComparePeriodPair {
            label: "今天对比昨天".to_string(),
            current_start_ts: local_day_bounds_ts(today, tz_offset_secs).0,
            current_end_ts: local_day_bounds_ts(today, tz_offset_secs).1,
            current_label: "今天".to_string(),
            previous_start_ts: local_day_bounds_ts(yesterday, tz_offset_secs).0,
            previous_end_ts: local_day_bounds_ts(yesterday, tz_offset_secs).1,
            previous_label: "昨天".to_string(),
        });
    }

    if text.contains("上周") {
        let cur_wd = today.weekday().num_days_from_monday() as i64;
        let this_mon = today - Duration::days(cur_wd);
        let last_mon = this_mon - Duration::days(7);
        let prev_mon = last_mon - Duration::days(7);
        return Some(ComparePeriodPair {
            label: "上周对比上上周".to_string(),
            current_start_ts: local_day_bounds_ts(last_mon, tz_offset_secs).0,
            current_end_ts: local_day_bounds_ts(this_mon, tz_offset_secs).0,
            current_label: "上周".to_string(),
            previous_start_ts: local_day_bounds_ts(prev_mon, tz_offset_secs).0,
            previous_end_ts: local_day_bounds_ts(last_mon, tz_offset_secs).0,
            previous_label: "上上周".to_string(),
        });
    }

    if text.contains("本周") {
        let cur_wd = today.weekday().num_days_from_monday() as i64;
        let this_mon = today - Duration::days(cur_wd);
        let last_mon = this_mon - Duration::days(7);
        let prev_same_day = last_mon + Duration::days(cur_wd);
        return Some(ComparePeriodPair {
            label: "本周对比上周同期".to_string(),
            current_start_ts: local_day_bounds_ts(this_mon, tz_offset_secs).0,
            current_end_ts: local_day_bounds_ts(today, tz_offset_secs).1,
            current_label: "本周至今".to_string(),
            previous_start_ts: local_day_bounds_ts(last_mon, tz_offset_secs).0,
            previous_end_ts: local_day_bounds_ts(prev_same_day, tz_offset_secs).1,
            previous_label: "上周同期".to_string(),
        });
    }

    if text.contains("上月") {
        let (prev_y, prev_m) = shift_year_month(today.year(), today.month(), -1);
        let (prev2_y, prev2_m) = shift_year_month(today.year(), today.month(), -2);
        let cur_first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)?;
        let prev_first = NaiveDate::from_ymd_opt(prev_y, prev_m, 1)?;
        let prev2_first = NaiveDate::from_ymd_opt(prev2_y, prev2_m, 1)?;
        return Some(ComparePeriodPair {
            label: "上月对比上上月".to_string(),
            current_start_ts: local_day_bounds_ts(prev_first, tz_offset_secs).0,
            current_end_ts: local_day_bounds_ts(cur_first, tz_offset_secs).0,
            current_label: "上月".to_string(),
            previous_start_ts: local_day_bounds_ts(prev2_first, tz_offset_secs).0,
            previous_end_ts: local_day_bounds_ts(prev_first, tz_offset_secs).0,
            previous_label: "上上月".to_string(),
        });
    }

    if text.contains("本月") {
        let (prev_y, prev_m) = shift_year_month(today.year(), today.month(), -1);
        let cur_first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)?;
        let prev_first = NaiveDate::from_ymd_opt(prev_y, prev_m, 1)?;
        let prev_same = clamp_date_to_month(prev_y, prev_m, today.day());
        return Some(ComparePeriodPair {
            label: "本月对比上月同期".to_string(),
            current_start_ts: local_day_bounds_ts(cur_first, tz_offset_secs).0,
            current_end_ts: local_day_bounds_ts(today, tz_offset_secs).1,
            current_label: "本月至今".to_string(),
            previous_start_ts: local_day_bounds_ts(prev_first, tz_offset_secs).0,
            previous_end_ts: local_day_bounds_ts(prev_same, tz_offset_secs).1,
            previous_label: format!("上月同期（至{}）", prev_same.format("%m-%d")),
        });
    }

    None
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeltaMetric {
    pub current: i64,
    pub previous: i64,
    pub pct: Option<f64>,
    pub note: Option<String>,
}

/// 计算环比指标；上期为零时诚实返回 `pct: None` 与说明文本，绝不伪造 100% 或除零。
pub fn compute_delta_metric(current: i64, previous: i64) -> DeltaMetric {
    if previous == 0 {
        return DeltaMetric {
            current,
            previous,
            pct: None,
            note: Some("上期为零，无法计算环比".to_string()),
        };
    }
    let raw_pct = ((current as f64 - previous as f64) / (previous.abs() as f64)) * 100.0;
    let rounded = (raw_pct * 10.0).round() / 10.0;
    DeltaMetric {
        current,
        previous,
        pct: Some(rounded),
        note: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleSlot {
    pub start_ts: i64,
    pub end_ts: i64,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleConflictItem {
    pub source: String,
    pub id: String,
    pub title: String,
    pub start_ts: i64,
    pub end_ts: i64,
}

/// 检测给定起始时刻与时长（分钟）是否与已有忙碌项冲突，结果按 `start_ts` 升序返回。
pub fn find_schedule_conflicts(
    start_ts: i64,
    duration_minutes: i64,
    busy_items: &[ScheduleConflictItem],
) -> Vec<ScheduleConflictItem> {
    let dur_secs = duration_minutes.max(1).saturating_mul(60);
    let end_ts = start_ts.saturating_add(dur_secs);
    let mut hits: Vec<ScheduleConflictItem> = busy_items
        .iter()
        .filter(|item| {
            if item.end_ts > item.start_ts {
                start_ts < item.end_ts && item.start_ts < end_ts
            } else {
                item.start_ts >= start_ts && item.start_ts < end_ts
            }
        })
        .cloned()
        .collect();
    hits.sort_by_key(|item| (item.start_ts, item.id.clone()));
    hits
}

/// 在指定日期的工作时间窗内计算可容纳 `duration_minutes` 的全部空闲时段。
pub fn compute_free_slots(
    date: NaiveDate,
    work_start_hhmm: &str,
    work_end_hhmm: &str,
    duration_minutes: i64,
    busy_items: &[ScheduleConflictItem],
    tz_offset_secs: Option<i32>,
) -> Vec<ScheduleSlot> {
    let start_m = parse_hhmm_minutes(work_start_hhmm).unwrap_or(9 * 60);
    let end_m = parse_hhmm_minutes(work_end_hhmm).unwrap_or(18 * 60);
    if end_m <= start_m {
        return Vec::new();
    }
    let dur_secs = duration_minutes.max(1).saturating_mul(60);
    let win_start = resolve_local_datetime_in_tz(date, start_m / 60, start_m % 60, tz_offset_secs);
    let win_end = resolve_local_datetime_in_tz(date, end_m / 60, end_m % 60, tz_offset_secs);
    if win_end <= win_start {
        return Vec::new();
    }

    let mut blocked: Vec<(i64, i64)> = busy_items
        .iter()
        .filter_map(|item| {
            let item_end = if item.end_ts > item.start_ts {
                item.end_ts
            } else {
                item.start_ts.saturating_add(1800)
            };
            let s = item.start_ts.max(win_start);
            let e = item_end.min(win_end);
            if e > s {
                Some((s, e))
            } else {
                None
            }
        })
        .collect();
    blocked.sort_unstable();

    let mut merged: Vec<(i64, i64)> = Vec::with_capacity(blocked.len());
    for (s, e) in blocked {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }

    let mut slots = Vec::new();
    let mut cursor = win_start;
    for (bs, be) in merged {
        if bs.saturating_sub(cursor) >= dur_secs {
            slots.push(ScheduleSlot {
                start_ts: cursor,
                end_ts: bs,
                label: format!(
                    "{}-{}",
                    format_hhmm_in_tz(cursor, tz_offset_secs),
                    format_hhmm_in_tz(bs, tz_offset_secs)
                ),
            });
        }
        cursor = cursor.max(be);
    }
    if win_end.saturating_sub(cursor) >= dur_secs {
        slots.push(ScheduleSlot {
            start_ts: cursor,
            end_ts: win_end,
            label: format!(
                "{}-{}",
                format_hhmm_in_tz(cursor, tz_offset_secs),
                format_hhmm_in_tz(win_end, tz_offset_secs)
            ),
        });
    }
    slots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_relative_and_chinese_dates() {
        // 锚定在某天本地 10:00
        let anchor_date = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let anchor_ts = local_date_time_ts(anchor_date, 10, 0);

        let r1 = parse_temporal_expression("半小时后提醒我回复客户", anchor_ts).unwrap();
        assert_eq!(r1.remind_at_ts, anchor_ts + 1800);

        let r2 = parse_temporal_expression("明天下午3点跟进优炜芯报价", anchor_ts).unwrap();
        let expected_r2 = local_date_time_ts(anchor_date + Duration::days(1), 15, 0);
        assert_eq!(r2.due_at_ts, expected_r2);

        let r3 = parse_temporal_expression("请今天下班前发报价单", anchor_ts).unwrap();
        let expected_r3 = local_date_time_ts(anchor_date, 17, 0);
        assert_eq!(r3.due_at_ts, expected_r3);
        assert!(r3.remind_at_ts < r3.due_at_ts);

        let r4 = parse_temporal_expression("周五前务必确认船期", anchor_ts).unwrap();
        // 2026-12-07 is Monday -> Friday is 2026-12-11 at 15:00
        let expected_r4 = local_date_time_ts(NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(), 15, 0);
        assert_eq!(r4.due_at_ts, expected_r4);
        assert_eq!(r4.remind_at_ts, expected_r4 - 3600);
    }

    #[test]
    fn test_quiet_hours_overnight_and_snooze() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let ts_2300 = local_date_time_ts(day, 23, 0);
        let ts_0730 = local_date_time_ts(day, 7, 30);
        let ts_1400 = local_date_time_ts(day, 14, 0);

        assert!(is_within_quiet_hours(ts_2300, "22:30", "08:30"));
        assert!(is_within_quiet_hours(ts_0730, "22:30", "08:30"));
        assert!(!is_within_quiet_hours(ts_1400, "22:30", "08:30"));

        let snoozed = compute_snooze_until(ts_1400, "tomorrow_morning");
        assert_eq!(snoozed, local_date_time_ts(day + Duration::days(1), 9, 0));
    }

    #[test]
    fn test_bounds_landmarks_business_days_compare_and_agenda() {
        let utc_zero = Some(0);
        let d_mar31 = NaiveDate::from_ymd_opt(2026, 3, 31).unwrap();
        let (s, e) = local_day_bounds_ts(d_mar31, utc_zero);
        assert_eq!(e - s, 86_400);

        let lm = month_landmarks_ts(s + 3600, utc_zero);
        assert_eq!(
            lm.month_start_ts,
            local_day_bounds_ts(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(), utc_zero).0
        );
        assert_eq!(
            lm.month_end_ts,
            local_day_bounds_ts(NaiveDate::from_ymd_opt(2026, 4, 1).unwrap(), utc_zero).0
        );
        assert_eq!(
            lm.prev_month_start_ts,
            local_day_bounds_ts(NaiveDate::from_ymd_opt(2026, 2, 1).unwrap(), utc_zero).0
        );
        assert_eq!(
            lm.prev_month_end_ts,
            local_day_bounds_ts(NaiveDate::from_ymd_opt(2026, 2, 28).unwrap(), utc_zero).1
        );

        let cmp_month = resolve_compare_periods("本月", s + 3600, utc_zero).unwrap();
        assert_eq!(cmp_month.previous_end_ts, lm.prev_month_end_ts);
        let cmp_last_n = resolve_compare_periods("近7天", s + 3600, utc_zero).unwrap();
        assert_eq!(cmp_last_n.current_end_ts - cmp_last_n.current_start_ts, 7 * 86_400);
        assert_eq!(cmp_last_n.previous_end_ts - cmp_last_n.previous_start_ts, 7 * 86_400);
        let cmp_around = resolve_compare_periods("2026-03-15前后3天", s, utc_zero).unwrap();
        assert_eq!(cmp_around.current_end_ts - cmp_around.current_start_ts, 3 * 86_400);
        assert_eq!(cmp_around.previous_end_ts, cmp_around.current_start_ts);
        assert!(resolve_compare_periods("今天", s, utc_zero).is_some());
        assert!(resolve_compare_periods("昨天", s, utc_zero).is_some());
        assert!(resolve_compare_periods("本周", s, utc_zero).is_some());
        assert!(resolve_compare_periods("上周", s, utc_zero).is_some());
        assert!(resolve_compare_periods("上月", s, utc_zero).is_some());

        // Friday + 1 business day (skipping weekend + Monday holiday) => Tuesday
        let fri = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let mon_hol = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let tue = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        assert_eq!(add_business_days(fri, 1, &[mon_hol]), tue);
        assert_eq!(add_business_days(tue, -1, &[mon_hol]), fri);

        let d_zero = compute_delta_metric(5, 0);
        assert_eq!(d_zero.pct, None);
        assert_eq!(d_zero.note.as_deref(), Some("上期为零，无法计算环比"));
        let d_up = compute_delta_metric(15, 10);
        assert_eq!(d_up.pct, Some(50.0));
        assert!(d_up.note.is_none());

        let day_start = local_day_bounds_ts(NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(), utc_zero).0;
        let busy = vec![
            ScheduleConflictItem {
                source: "commitment".into(),
                id: "c1".into(),
                title: "客户对账".into(),
                start_ts: day_start + 10 * 3600,
                end_ts: day_start + 11 * 3600,
            },
            ScheduleConflictItem {
                source: "proactive".into(),
                id: "p1".into(),
                title: "船期确认".into(),
                start_ts: day_start + 14 * 3600,
                end_ts: day_start + 15 * 3600,
            },
        ];
        let conflicts = find_schedule_conflicts(day_start + 10 * 3600 + 1800, 60, &busy);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].id, "c1");

        let free = compute_free_slots(
            NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
            "09:00",
            "18:00",
            60,
            &busy,
            utc_zero,
        );
        assert_eq!(free.len(), 3);
        assert_eq!(free[0].label, "09:00-10:00");
        assert_eq!(free[1].label, "11:00-14:00");
        assert_eq!(free[2].label, "15:00-18:00");
    }
}
