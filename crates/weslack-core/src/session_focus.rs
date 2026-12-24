//! 多轮对话焦点接地状态机（Conversational Focus Grounding）。
//!
//! 解决主分身连续追问时「他 / 她 / 上面 / 刚才 / 那件事 / 对比上个月」丢失实体焦点的问题，
//! 同时内置：
//! - `@人名` / `#频道` 显式钉选覆盖（ExplicitPin）；
//! - 话题切换自动清空旧焦点（TopicChange）；
//! - TTL 超时失效（默认 1800 秒）；
//! - 受众指纹（`audience_fp`）变更时原子重置 `entity_ids` / `session_ids`，防跨圈层串味。

use serde::{Deserialize, Serialize};

pub const DEFAULT_FOCUS_TTL_SECS: i64 = 1800;

fn default_focus_ttl() -> i64 {
    DEFAULT_FOCUS_TTL_SECS
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ConversationFocus {
    pub entity_ids: Vec<String>,
    pub session_ids: Vec<String>,
    pub channel_id: Option<String>,
    pub time_window: Option<String>,
    pub active_kind: Option<String>,
    pub audience_fp: String,
    pub last_query: String,
    pub updated_ts: i64,
    #[serde(default = "default_focus_ttl")]
    pub ttl_secs: i64,
}

impl Default for ConversationFocus {
    fn default() -> Self {
        Self {
            entity_ids: Vec::new(),
            session_ids: Vec::new(),
            channel_id: None,
            time_window: None,
            active_kind: None,
            audience_fp: String::new(),
            last_query: String::new(),
            updated_ts: 0,
            ttl_secs: DEFAULT_FOCUS_TTL_SECS,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FocusMode {
    FollowUp,
    TopicChange,
    ExplicitPin,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroundedQuery {
    pub effective_query: String,
    pub focus: ConversationFocus,
    pub mode: FocusMode,
    pub focus_reset_reason: Option<String>,
}

fn extract_sigil_pins(query: &str, sigil: char) -> Vec<String> {
    let mut pins = Vec::new();
    let chars: Vec<char> = query.chars().collect();
    let mut idx = 0usize;
    while idx < chars.len() {
        if chars[idx] == sigil {
            let mut end = idx + 1;
            while end < chars.len() {
                let c = chars[end];
                if c.is_whitespace()
                    || matches!(
                        c,
                        '@' | '#' | '，' | '。' | '、' | '？' | '?' | '！' | '!' | '：' | ':' | ',' | ';' | '；'
                    )
                {
                    break;
                }
                end += 1;
            }
            if end > idx + 1 {
                let token: String = chars[idx + 1..end].iter().collect();
                let cleaned = token.trim().to_string();
                if !cleaned.is_empty() && !pins.iter().any(|p| p == &cleaned) {
                    pins.push(cleaned);
                }
            }
            idx = end;
        } else {
            idx += 1;
        }
    }
    pins
}

fn detect_time_window(query: &str) -> Option<String> {
    for kw in [
        "今天", "昨天", "本周", "这周", "上周", "本月", "这个月", "上月", "上个月",
        "最近30天", "近30天", "最近14天", "近14天", "最近7天", "近7天", "近三天", "近3天",
    ] {
        if query.contains(kw) {
            return Some(kw.to_string());
        }
    }
    None
}

fn has_coreference_cue(query: &str) -> bool {
    const CUES: &[&str] = &[
        "他", "她", "它", "这人", "他们", "她们", "上面", "刚才", "那件事", "这个群", "那份",
        "上次", "再查", "对比", "那呢", "还有呢", "继续", "顺便", "同样", "这个项目", "那个",
        "上个月呢", "上周呢",
    ];
    CUES.iter().any(|c| query.contains(c))
}

fn has_explicit_topic_reset(query: &str) -> bool {
    const RESETS: &[&str] = &[
        "换个话题",
        "新问题",
        "清空上下文",
        "重新开始",
        "别管上面",
        "先不管这个",
        "重置焦点",
    ];
    RESETS.iter().any(|r| query.contains(r))
}

fn focus_has_anchor(focus: &ConversationFocus) -> bool {
    !focus.entity_ids.is_empty()
        || !focus.session_ids.is_empty()
        || focus
            .channel_id
            .as_deref()
            .map(|c| !c.trim().is_empty())
            .unwrap_or(false)
        || !focus.last_query.trim().is_empty()
}

/// 根据上一轮焦点、当前提问、受众指纹与当前时间戳计算接地后的查询与新焦点。
pub fn ground_turn_focus(
    prev: &ConversationFocus,
    query: &str,
    audience_fp: &str,
    now_ts: i64,
) -> GroundedQuery {
    let trimmed = query.trim();
    let ttl = if prev.ttl_secs > 0 {
        prev.ttl_secs
    } else {
        DEFAULT_FOCUS_TTL_SECS
    };

    let mut base = prev.clone();
    base.ttl_secs = ttl;
    let mut reset_reason: Option<String> = None;

    // 1. 受众指纹变更：强制原子清空跨轮实体/会话焦点，杜绝隐私串味
    let prev_fp = prev.audience_fp.trim();
    let next_fp = audience_fp.trim();
    if !prev_fp.is_empty() && prev_fp != next_fp {
        base.entity_ids.clear();
        base.session_ids.clear();
        base.channel_id = None;
        base.time_window = None;
        base.active_kind = None;
        base.last_query.clear();
        base.audience_fp = next_fp.to_string();
        reset_reason = Some("audience_changed".to_string());
    } else if prev.updated_ts > 0 && now_ts.saturating_sub(prev.updated_ts) > ttl {
        // 2. TTL 过期：清空陈旧焦点
        base.entity_ids.clear();
        base.session_ids.clear();
        base.channel_id = None;
        base.time_window = None;
        base.active_kind = None;
        base.last_query.clear();
        base.audience_fp = next_fp.to_string();
        reset_reason = Some("ttl_expired".to_string());
    } else {
        base.audience_fp = next_fp.to_string();
    }

    let time_hint = detect_time_window(trimmed);

    // 3. 显式 `@人名` / `#频道` 钉选覆盖（最高优先级）
    let at_pins = extract_sigil_pins(trimmed, '@');
    let hash_pins = extract_sigil_pins(trimmed, '#');
    if !at_pins.is_empty() || !hash_pins.is_empty() {
        if !at_pins.is_empty() {
            base.entity_ids = at_pins;
            base.session_ids.clear();
        }
        if let Some(ch) = hash_pins.first() {
            base.channel_id = Some(ch.clone());
        }
        if time_hint.is_some() {
            base.time_window = time_hint;
        }
        base.last_query = trimmed.to_string();
        base.updated_ts = now_ts;
        return GroundedQuery {
            effective_query: trimmed.to_string(),
            focus: base,
            mode: FocusMode::ExplicitPin,
            focus_reset_reason: reset_reason,
        };
    }

    // 4. 显式话题重置指令
    if has_explicit_topic_reset(trimmed) {
        base.entity_ids.clear();
        base.session_ids.clear();
        base.channel_id = None;
        base.time_window = time_hint;
        base.active_kind = None;
        base.last_query = trimmed.to_string();
        base.updated_ts = now_ts;
        return GroundedQuery {
            effective_query: trimmed.to_string(),
            focus: base,
            mode: FocusMode::TopicChange,
            focus_reset_reason: Some("explicit_reset".to_string()),
        };
    }

    // 5. 中文指代追问（仅在未因受众/TTL 清空且存在有效锚点时延续）
    if reset_reason.is_none() && focus_has_anchor(&base) && has_coreference_cue(trimmed) {
        let mut prefix_parts = Vec::new();
        if !base.entity_ids.is_empty() {
            prefix_parts.push(base.entity_ids.join(" "));
        }
        if let Some(ch) = base.channel_id.as_deref().filter(|s| !s.trim().is_empty()) {
            prefix_parts.push(format!("#{ch}"));
        }
        if prefix_parts.is_empty() && !base.last_query.trim().is_empty() {
            prefix_parts.push(base.last_query.trim().to_string());
        }
        let effective_query = if prefix_parts.is_empty() {
            trimmed.to_string()
        } else {
            format!("{} {}", prefix_parts.join(" "), trimmed)
        };
        if time_hint.is_some() {
            base.time_window = time_hint;
        }
        base.last_query = trimmed.to_string();
        base.updated_ts = now_ts;
        return GroundedQuery {
            effective_query,
            focus: base,
            mode: FocusMode::FollowUp,
            focus_reset_reason: None,
        };
    }

    // 6. 普通新话题切换
    let had_prior = focus_has_anchor(&base);
    base.entity_ids.clear();
    base.session_ids.clear();
    base.channel_id = None;
    base.time_window = time_hint;
    base.active_kind = None;
    base.last_query = trimmed.to_string();
    base.updated_ts = now_ts;
    GroundedQuery {
        effective_query: trimmed.to_string(),
        focus: base,
        mode: FocusMode::TopicChange,
        focus_reset_reason: reset_reason.or_else(|| {
            if had_prior {
                Some("topic_change".to_string())
            } else {
                None
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coreference_explicit_pin_ttl_and_audience_reset_behave_deterministically() {
        let base = ConversationFocus {
            entity_ids: vec!["王总".to_string()],
            session_ids: vec!["dm-wang".to_string()],
            channel_id: Some("ch-mold".to_string()),
            time_window: Some("本周".to_string()),
            active_kind: Some("person".to_string()),
            audience_fp: "chief|dm|abc".to_string(),
            last_query: "王总最近进度".to_string(),
            updated_ts: 1_000,
            ttl_secs: 1800,
        };

        // Coreference follow-up keeps entities and grounds query
        let fu = ground_turn_focus(&base, "他上次报价多少？对比上个月呢", "chief|dm|abc", 1_100);
        assert_eq!(fu.mode, FocusMode::FollowUp);
        assert_eq!(fu.focus.entity_ids, vec!["王总"]);
        assert!(fu.effective_query.contains("王总"));
        assert!(fu.focus_reset_reason.is_none());

        // Explicit @pin / #channel overrides cleanly
        let pinned = ground_turn_focus(&base, "@张总 #报价单 查下最近文件", "chief|dm|abc", 1_120);
        assert_eq!(pinned.mode, FocusMode::ExplicitPin);
        assert_eq!(pinned.focus.entity_ids, vec!["张总"]);
        assert_eq!(pinned.focus.channel_id.as_deref(), Some("报价单"));
        assert!(pinned.focus.session_ids.is_empty());

        // Topic change clears stale anchors
        let tc = ground_turn_focus(&base, "帮我整理一下今天的日程", "chief|dm|abc", 1_150);
        assert_eq!(tc.mode, FocusMode::TopicChange);
        assert!(tc.focus.entity_ids.is_empty());
        assert_eq!(tc.focus_reset_reason.as_deref(), Some("topic_change"));

        // TTL expiry clears stale anchors even for coreference wording
        let expired = ground_turn_focus(&base, "他刚才发的那份报价呢", "chief|dm|abc", 3_500);
        assert_eq!(expired.mode, FocusMode::TopicChange);
        assert!(expired.focus.entity_ids.is_empty());
        assert_eq!(expired.focus_reset_reason.as_deref(), Some("ttl_expired"));

        // Audience mismatch resets incompatible entity_ids / session_ids immediately
        let aud = ground_turn_focus(&base, "他刚才说的底价呢", "group|ext|xyz", 1_100);
        assert_eq!(aud.mode, FocusMode::TopicChange);
        assert!(aud.focus.entity_ids.is_empty());
        assert!(aud.focus.session_ids.is_empty());
        assert!(aud.focus.channel_id.is_none());
        assert_eq!(aud.focus_reset_reason.as_deref(), Some("audience_changed"));
    }
}
