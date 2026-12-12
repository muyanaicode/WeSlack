use crate::models::{DegradationKind, NormalizedMessage, RawChatMessage};
use std::collections::{HashSet, VecDeque};

/// 按 PRD §3 开源能力缺口优雅降级规范清洗消息，防止语音/引用/合并转发/V2加密图片阻塞入库。
pub fn normalize_raw_message(raw: &RawChatMessage, segmented_terms: String) -> NormalizedMessage {
    let msg_type = raw.msg_type.trim().to_lowercase();
    let trimmed = raw.content.trim();

    let (display_text, degradation) = match msg_type.as_str() {
        "voice" | "audio" => {
            if let Some(t) = raw.transcript.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                (format!("[语音转文字] {}", t), DegradationKind::None)
            } else if trimmed.starts_with("[语音") {
                (
                    format!("{}（端侧暂未转写）", trimmed),
                    DegradationKind::VoiceUntranscribed,
                )
            } else if !trimmed.is_empty() && !trimmed.starts_with('<') {
                (trimmed.to_string(), DegradationKind::None)
            } else {
                ("[语音消息暂未转写]".to_string(), DegradationKind::VoiceUntranscribed)
            }
        }
        "quote" | "reply" => {
            if raw.quoted_sender.is_none() && trimmed.contains("<refermsg") {
                if let Some((outer, sender, prev)) = crate::wechat_xml::parse_quote_xml(trimmed) {
                    let outer_clean = if outer.is_empty() {
                        "（引用回复）".to_string()
                    } else {
                        outer
                    };
                    let formatted = if prev.is_empty() {
                        outer_clean
                    } else {
                        format!("{} （引用 @{}: {}）", outer_clean, sender, prev)
                    };
                    return NormalizedMessage {
                        message_id: raw.message_id.clone(),
                        session_id: raw.session_id.clone(),
                        session_title: raw.session_title.clone(),
                        sender_id: raw.sender_id.clone(),
                        sender_name: raw.sender_name.clone(),
                        timestamp: raw.timestamp,
                        msg_type,
                        display_text: formatted,
                        segmented_terms,
                        degradation: DegradationKind::QuoteCollapsed,
                        source_channel: raw.source_channel.clone(),
                    };
                }
            }
            let clean_outer = strip_xml_noise(trimmed);
            let outer = if clean_outer.is_empty() {
                "（引用回复）".to_string()
            } else {
                clean_outer
            };
            match (&raw.quoted_sender, &raw.quoted_preview) {
                (Some(sender), Some(prev)) if !prev.trim().is_empty() => (
                    format!("{} （引用 @{}: {}）", outer, sender.trim(), strip_xml_noise(prev)),
                    DegradationKind::QuoteCollapsed,
                ),
                _ => (outer, DegradationKind::QuoteCollapsed),
            }
        }
        "forward" | "chatrecord" | "merged_forward" => {
            if let Some(unpacked) = crate::wechat_xml::parse_merged_forward_xml(trimmed) {
                (unpacked.format_display(), DegradationKind::None)
            } else {
                let summary = strip_xml_noise(trimmed);
                let label = if summary.is_empty() {
                    "[合并转发摘要] 多条历史聊天记录（端侧仅保留外层元数据）".to_string()
                } else {
                    format!("[合并转发摘要] {}", summary)
                };
                (label, DegradationKind::ForwardSummary)
            }
        }
        "image" | "pic" | "dat_image" => {
            if let Some(ocr) = raw.transcript.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                (format!("[屏幕视觉文本] {}", ocr), DegradationKind::None)
            } else {
                ("[图片消息·端侧未解密]".to_string(), DegradationKind::ImageEncrypted)
            }
        }
        "miniprogram" | "article_link" | "video_channel" | "transfer" | "location"
        | "contact_card" | "link_or_file" => {
            if let Some(card) = crate::wechat_xml::parse_wechat_rich_card_xml(trimmed) {
                (card.format_display(), DegradationKind::None)
            } else {
                let clean = strip_xml_noise(trimmed);
                let fallback = if clean.is_empty() {
                    "[微信生态卡片摘要]".to_string()
                } else {
                    clean
                };
                (fallback, DegradationKind::None)
            }
        }
        _ => {
            if trimmed.contains("<recorditem") {
                if let Some(unpacked) = crate::wechat_xml::parse_merged_forward_xml(trimmed) {
                    (unpacked.format_display(), DegradationKind::None)
                } else {
                    let clean = strip_xml_noise(trimmed);
                    let fallback = if clean.is_empty() {
                        "[非纯文本消息摘要]".to_string()
                    } else {
                        clean
                    };
                    (fallback, DegradationKind::None)
                }
            } else if trimmed.contains("<refermsg") {
                if let Some((outer, sender, prev)) = crate::wechat_xml::parse_quote_xml(trimmed) {
                    let outer_clean = if outer.is_empty() {
                        "（引用回复）".to_string()
                    } else {
                        outer
                    };
                    let formatted = if prev.is_empty() {
                        outer_clean
                    } else {
                        format!("{} （引用 @{}: {}）", outer_clean, sender, prev)
                    };
                    (formatted, DegradationKind::QuoteCollapsed)
                } else {
                    let clean = strip_xml_noise(trimmed);
                    (
                        if clean.is_empty() { "[非纯文本消息摘要]".to_string() } else { clean },
                        DegradationKind::None,
                    )
                }
            } else if let Some(card) = crate::wechat_xml::parse_wechat_rich_card_xml(trimmed) {
                (card.format_display(), DegradationKind::None)
            } else {
                let clean = strip_xml_noise(trimmed);
                let fallback = if clean.is_empty() {
                    "[非纯文本消息摘要]".to_string()
                } else {
                    clean
                };
                (fallback, DegradationKind::None)
            }
        }
    };

    NormalizedMessage {
        message_id: raw.message_id.clone(),
        session_id: raw.session_id.clone(),
        session_title: raw.session_title.clone(),
        sender_id: raw.sender_id.clone(),
        sender_name: raw.sender_name.clone(),
        timestamp: raw.timestamp,
        msg_type,
        display_text,
        segmented_terms,
        degradation,
        source_channel: raw.source_channel.clone(),
    }
}

fn strip_xml_noise(input: &str) -> String {
    if !input.contains('<') || !input.contains('>') {
        return input.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    let mut out = String::with_capacity(input.len());
    let mut inside_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => inside_tag = true,
            '>' => {
                inside_tag = false;
                out.push(' ');
            }
            _ if !inside_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 路径 B（屏幕视觉 OCR 零侵入默认模式）：滚动窗口字符 2-gram Jaccard 去重器。
pub struct VisualOcrDeduplicator {
    window_capacity: usize,
    similarity_threshold: f64,
    recent: VecDeque<(String, HashSet<String>)>,
}

impl VisualOcrDeduplicator {
    pub fn new(window_capacity: usize, similarity_threshold: f64) -> Self {
        Self {
            window_capacity: window_capacity.max(4),
            similarity_threshold: similarity_threshold.clamp(0.5, 0.99),
            recent: VecDeque::new(),
        }
    }

    pub fn should_accept(&mut self, session_id: &str, ocr_line: &str) -> bool {
        let normalized: String = ocr_line
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if normalized.chars().count() < 2 {
            return false;
        }
        let grams = char_bigrams(&normalized);
        for (prev_session, prev_grams) in &self.recent {
            if prev_session == session_id && jaccard(&grams, prev_grams) >= self.similarity_threshold {
                return false;
            }
        }
        if self.recent.len() >= self.window_capacity {
            self.recent.pop_front();
        }
        self.recent.push_back((session_id.to_string(), grams));
        true
    }
}

fn char_bigrams(text: &str) -> HashSet<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() < 2 {
        return chars.into_iter().map(|c| c.to_string()).collect();
    }
    chars
        .windows(2)
        .map(|pair| pair.iter().collect::<String>())
        .collect()
}

fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = a.union(b).count() as f64;
    if union == 0.0 {
        0.0
    } else {
        inter / union
    }
}
