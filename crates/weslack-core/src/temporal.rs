//! 确定性中英文相对/绝对时间解析与免打扰时段计算（锚定消息发生时刻 `anchor_ts`）。
//! 零外部新依赖，生产代码错误一律显式安全兜底。

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Timelike};
use regex::Regex;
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
}
