//! 销售回复大脑核心确定性审计器（P0-1）：
//! 1. 会话内连续 `#1..#N` 消息编号与 `QuoteCollapsed` / `ImageEncrypted` 反幻觉透传；
//! 2. 跨消息报价/数字矛盾检测（基于 `memory::extract_all_amounts` 归一化数值比较）；
//! 3. 回复草稿软硬承诺词风控红警与模糊交期提示；
//! 4. 长窗口（默认 150 条）6 维履约欠账收拢；
//! 5. 外贸双语「中文意思」回译兜底与正交双策略辅助工具。

use crate::memory::extract_all_amounts;
use crate::models::{
    CommitmentWarning, DegradationKind, DualStrategyReplyBundle, FulfillmentDebtItem,
    NormalizedMessage, NumberedTranscriptItem, PriceConflictAlert, ReplyStrategyOption,
    UnseenReferenceNotice,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// 销售回复与履约审计默认长窗口消息数。
pub const DEFAULT_SALES_AUDIT_WINDOW: usize = 150;

/// 注入到 Prompt 的反幻觉硬指令。
pub const ANTI_HALLUCINATION_PROMPT_RULE: &str = "凡标为引用不可见或图片未读取的消息，必须显式声明「记录里看不到/未知」，严禁脑补内容，建议先点开原消息核查。";

/// 单会话销售与履约综合审计结果（供拟复上下文、`session_sales_audit` RPC 及前端展示使用）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionSalesAuditReport {
    pub session_id: String,
    pub scanned_messages: usize,
    #[serde(default)]
    pub price_conflicts: Vec<PriceConflictAlert>,
    #[serde(default)]
    pub unseen_references: Vec<UnseenReferenceNotice>,
    #[serde(default)]
    pub fulfillment_debts: Vec<FulfillmentDebtItem>,
    #[serde(default)]
    pub vague_deadline_seqs: Vec<usize>,
}

/// 根据消息降级类型生成不可见反幻觉提示；正常可见消息返回 `None`。
pub fn invisible_notice_for_message(
    degradation: DegradationKind,
    display_text: &str,
) -> Option<String> {
    match degradation {
        DegradationKind::QuoteCollapsed => {
            if display_text.contains("（引用 @") {
                Some(
                    "该消息为折叠引用，仅可见局部预览，完整被引用内容记录里看不到/未知，严禁脑补未显示部分"
                        .to_string(),
                )
            } else {
                Some(
                    "引用内容在记录里看不到/未知，是否已发未知，严禁脑补内容，建议先点开原消息核查"
                        .to_string(),
                )
            }
        }
        DegradationKind::ImageEncrypted => Some(
            "图片未读取/未解密，画面内容记录里看不到/未知，严禁脑补图片内容".to_string(),
        ),
        DegradationKind::VoiceUntranscribed => Some(
            "语音暂未转写，口述内容记录里看不到/未知，严禁脑补语音内容".to_string(),
        ),
        DegradationKind::ForwardSummary => Some(
            "合并转发仅保留外层摘要，完整聊天内容记录里看不到/未知，严禁脑补细节".to_string(),
        ),
        DegradationKind::None => None,
    }
}

/// 将按时间正序排列的消息列表编号为 `#1..#N`，并附带主理人判定与不可见反幻觉提示。
pub fn build_numbered_transcript_from_messages(
    messages: &[NormalizedMessage],
    owners: &HashSet<String>,
) -> Vec<NumberedTranscriptItem> {
    messages
        .iter()
        .enumerate()
        .map(|(idx, m)| {
            let sid_l = m.sender_id.trim().to_ascii_lowercase();
            let sname_l = m.sender_name.trim().to_ascii_lowercase();
            let is_owner = owners.contains(&sid_l) || owners.contains(&sname_l);
            let invisible_notice = invisible_notice_for_message(m.degradation, &m.display_text);
            NumberedTranscriptItem {
                seq_no: idx + 1,
                message_id: m.message_id.clone(),
                timestamp: m.timestamp,
                sender_name: m.sender_name.clone(),
                is_owner,
                display_text: m.display_text.clone(),
                degradation: m.degradation,
                invisible_notice,
            }
        })
        .collect()
}

/// 格式化带 `#1..#N` 序号与不可见警告的聊天正文（供 LLM Prompt / ACP 上下文复用）。
pub fn format_numbered_transcript_for_prompt(
    items: &[NumberedTranscriptItem],
    max_line_chars: usize,
) -> (String, Vec<UnseenReferenceNotice>) {
    let mut lines = Vec::with_capacity(items.len());
    let mut unseen = Vec::new();
    for item in items {
        let ts_label = chrono::DateTime::from_timestamp(item.timestamp, 0)
            .map(|d| d.format("%m-%d %H:%M").to_string())
            .unwrap_or_default();
        let speaker = if item.is_owner {
            format!("{}(我)", truncate_chars(&item.sender_name, 16))
        } else {
            truncate_chars(&item.sender_name, 16)
        };
        let body = truncate_chars(item.display_text.trim(), max_line_chars);
        if let Some(notice) = item.invisible_notice.as_ref() {
            lines.push(format!(
                "[#{} {}] {}: {} [不可见警告: {}]",
                item.seq_no, ts_label, speaker, body, notice
            ));
            unseen.push(UnseenReferenceNotice {
                seq_no: item.seq_no,
                message_id: item.message_id.clone(),
                kind: item.degradation,
                notice: format!("#{} {}", item.seq_no, notice),
            });
        } else {
            lines.push(format!("[#{} {}] {}: {}", item.seq_no, ts_label, speaker, body));
        }
    }
    (lines.join("\n"), unseen)
}

/// 实时跨消息报价/数字矛盾检测：
/// - 支持 `2w` / `4w` / `20万` / `5k` / `1.5万` / `¥` / `$` 归一化数值比较；
/// - 同一数值不同写法（如 `#21 2w` vs `#22 2万`）不误报；
/// - 跨消息数字集合不一致（如 `#21 2w和4w` vs `#22 4万和20万`）精准输出 `#a vs #b` 警告。
pub fn detect_cross_message_price_conflicts(
    items: &[NumberedTranscriptItem],
) -> Vec<PriceConflictAlert> {
    struct MsgPriceSnap {
        seq_no: usize,
        by_currency: BTreeMap<String, BTreeMap<String, String>>,
    }

    let mut snaps: Vec<MsgPriceSnap> = Vec::new();
    for item in items {
        let extracted = extract_all_amounts(&item.display_text);
        if extracted.is_empty() {
            continue;
        }
        let mut by_currency: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for amt in extracted {
            by_currency
                .entry(amt.currency)
                .or_default()
                .entry(amt.normalized_key)
                .or_insert(amt.raw);
        }
        snaps.push(MsgPriceSnap {
            seq_no: item.seq_no,
            by_currency,
        });
    }

    let mut alerts = Vec::new();
    let mut seen_pairs: HashSet<(usize, usize, String)> = HashSet::new();

    for idx in 1..snaps.len() {
        let cur = &snaps[idx];
        for (currency, cur_map) in &cur.by_currency {
            // 向前寻找最近一条同币种含金额的消息（窗口内距离 <= 40 条消息）
            for prev in snaps[..idx].iter().rev() {
                if cur.seq_no.saturating_sub(prev.seq_no) > 40 {
                    break;
                }
                let Some(prev_map) = prev.by_currency.get(currency) else {
                    continue;
                };
                let prev_keys: BTreeSet<&String> = prev_map.keys().collect();
                let cur_keys: BTreeSet<&String> = cur_map.keys().collect();
                if prev_keys != cur_keys {
                    let pair_key = (prev.seq_no, cur.seq_no, currency.clone());
                    if seen_pairs.insert(pair_key) {
                        let amounts_a: Vec<String> = prev_map.values().cloned().collect();
                        let amounts_b: Vec<String> = cur_map.values().cloned().collect();
                        let summary = format!(
                            "#{}（{}）与 #{}（{}）数字对不上，是否笔误需人工确认",
                            prev.seq_no,
                            amounts_a.join("、"),
                            cur.seq_no,
                            amounts_b.join("、")
                        );
                        alerts.push(PriceConflictAlert {
                            seq_a: prev.seq_no,
                            seq_b: cur.seq_no,
                            amounts_a,
                            amounts_b,
                            summary,
                        });
                    }
                }
                break;
            }
        }
    }

    // 保留最近最多 6 条高相关冲突（按时间正序输出）
    if alerts.len() > 6 {
        alerts = alerts.split_off(alerts.len() - 6);
    }
    alerts
}

struct CommitmentRule {
    phrase: &'static str,
    kind: &'static str,
    is_ascii: bool,
    template: &'static str,
}

const COMMITMENT_RULES: &[CommitmentRule] = &[
    // 硬保证与明确交付承诺（长短语优先，防重复子串命中）
    CommitmentRule {
        phrase: "definitely ship",
        kind: "delivery",
        is_ascii: true,
        template: "注意：回复里的「{}」属于明确发货承诺，发之前请确认排期无误",
    },
    CommitmentRule {
        phrase: "一定发货",
        kind: "delivery",
        is_ascii: false,
        template: "注意：回复里的「{}」属于明确发货承诺，发之前请确认仓库真能发出",
    },
    CommitmentRule {
        phrase: "guaranteed",
        kind: "guarantee",
        is_ascii: true,
        template: "注意：回复里的「{}」属于强保证口径，发之前请确认已核实底线",
    },
    CommitmentRule {
        phrase: "guarantee",
        kind: "guarantee",
        is_ascii: true,
        template: "注意：回复里的「{}」属于强保证口径，发之前请确认已核实底线",
    },
    CommitmentRule {
        phrase: "promise",
        kind: "guarantee",
        is_ascii: true,
        template: "注意：回复里的「{}」属于正式承诺，发之前请确认真能兑现",
    },
    CommitmentRule {
        phrase: "for sure",
        kind: "guarantee",
        is_ascii: true,
        template: "注意：回复里的「{}」属于强保证口径，发之前请确认无意外风险",
    },
    CommitmentRule {
        phrase: "保证",
        kind: "guarantee",
        is_ascii: false,
        template: "注意：回复里的「{}」属于强保证口径，发之前请确认已核实底线",
    },
    CommitmentRule {
        phrase: "包过",
        kind: "guarantee",
        is_ascii: false,
        template: "注意：回复里的「{}」属于强保证口径，发之前请确认边界与责任",
    },
    CommitmentRule {
        phrase: "一定能",
        kind: "guarantee",
        is_ascii: false,
        template: "注意：回复里的「{}」属于强保证口径，发之前请确认真能按约完成",
    },
    CommitmentRule {
        phrase: "肯定没问题",
        kind: "guarantee",
        is_ascii: false,
        template: "注意：回复里的「{}」属于兜底承诺，发之前请确认已核实细节",
    },
    CommitmentRule {
        phrase: "确保",
        kind: "guarantee",
        is_ascii: false,
        template: "注意：回复里的「{}」属于强保证口径，发之前请确认执行人已落实",
    },
    CommitmentRule {
        phrase: "绝不延误",
        kind: "delivery",
        is_ascii: false,
        template: "注意：回复里的「{}」属于交付零延误承诺，发之前请确认产线与物流",
    },
    // 时间与即时处理承诺
    CommitmentRule {
        phrase: "immediately",
        kind: "time_deadline",
        is_ascii: true,
        template: "注意：回复里的「{}」是即时处理承诺，发之前请确认真能立刻处理",
    },
    CommitmentRule {
        phrase: "right away",
        kind: "time_deadline",
        is_ascii: true,
        template: "注意：回复里的「{}」是即时处理承诺，发之前请确认真能立刻处理",
    },
    CommitmentRule {
        phrase: "this week",
        kind: "time_deadline",
        is_ascii: true,
        template: "注意：回复里的「{}」是时间承诺，发之前请确认本周内真能处理",
    },
    CommitmentRule {
        phrase: "tomorrow",
        kind: "time_deadline",
        is_ascii: true,
        template: "注意：回复里的「{}」是时间承诺，发之前请确认明天真能按时处理",
    },
    CommitmentRule {
        phrase: "today",
        kind: "time_deadline",
        is_ascii: true,
        template: "注意：回复里的「{}」是承诺，发之前请确认真能按时处理",
    },
    CommitmentRule {
        phrase: "今天",
        kind: "time_deadline",
        is_ascii: false,
        template: "注意：回复里的「{}」是承诺，发之前请确认真能按时处理",
    },
    CommitmentRule {
        phrase: "今日",
        kind: "time_deadline",
        is_ascii: false,
        template: "注意：回复里的「{}」是承诺，发之前请确认真能按时处理",
    },
    CommitmentRule {
        phrase: "明天",
        kind: "time_deadline",
        is_ascii: false,
        template: "注意：回复里的「{}」是承诺，发之前请确认真能按时处理",
    },
    CommitmentRule {
        phrase: "明日",
        kind: "time_deadline",
        is_ascii: false,
        template: "注意：回复里的「{}」是承诺，发之前请确认真能按时处理",
    },
    CommitmentRule {
        phrase: "本周",
        kind: "time_deadline",
        is_ascii: false,
        template: "注意：回复里的「{}」是承诺，发之前请确认本周真能按时处理",
    },
    CommitmentRule {
        phrase: "这周",
        kind: "time_deadline",
        is_ascii: false,
        template: "注意：回复里的「{}」是承诺，发之前请确认本周真能按时处理",
    },
    CommitmentRule {
        phrase: "马上",
        kind: "time_deadline",
        is_ascii: false,
        template: "注意：回复里的「{}」是承诺，发之前请确认真能马上处理",
    },
    CommitmentRule {
        phrase: "立刻",
        kind: "time_deadline",
        is_ascii: false,
        template: "注意：回复里的「{}」是承诺，发之前请确认真能立刻处理",
    },
    CommitmentRule {
        phrase: "立即",
        kind: "time_deadline",
        is_ascii: false,
        template: "注意：回复里的「{}」是承诺，发之前请确认真能立即处理",
    },
    // 财务/价格让步承诺
    CommitmentRule {
        phrase: "free shipping",
        kind: "financial",
        is_ascii: true,
        template: "注意：回复里的「{}」涉及运费让步承诺，发之前请确认利润口径",
    },
    CommitmentRule {
        phrase: "discount",
        kind: "financial",
        is_ascii: true,
        template: "注意：回复里的「{}」涉及价格优惠承诺，发之前请确认报价底线",
    },
    CommitmentRule {
        phrase: "refund",
        kind: "financial",
        is_ascii: true,
        template: "注意：回复里的「{}」涉及退款承诺，发之前请确认售后审批",
    },
    CommitmentRule {
        phrase: "打折",
        kind: "financial",
        is_ascii: false,
        template: "注意：回复里的「{}」涉及价格优惠承诺，发之前请确认报价底线",
    },
    CommitmentRule {
        phrase: "包税",
        kind: "financial",
        is_ascii: false,
        template: "注意：回复里的「{}」涉及税费承诺，发之前请确认核算口径",
    },
    CommitmentRule {
        phrase: "包邮",
        kind: "financial",
        is_ascii: false,
        template: "注意：回复里的「{}」涉及运费承诺，发之前请确认核算口径",
    },
    CommitmentRule {
        phrase: "退款",
        kind: "financial",
        is_ascii: false,
        template: "注意：回复里的「{}」涉及退款承诺，发之前请确认财务与售后口径",
    },
    // 模糊交期提示
    CommitmentRule {
        phrase: "本月",
        kind: "vague_deadline",
        is_ascii: false,
        template: "提示：回复里的「{}」交期偏模糊，建议改成具体核对日期或确认后再给准信",
    },
    CommitmentRule {
        phrase: "尽快",
        kind: "vague_deadline",
        is_ascii: false,
        template: "提示：回复里的「{}」交期偏模糊，建议给出明确回复节点而非模糊口头答复",
    },
];

/// 纯确定性回复承诺审计器：
/// - 检出中英文软硬承诺词并输出人话红警；
/// - 若回复不含任何交期/保证/价格承诺（如纯共情、确认理解），返回空告警与安心标注 `本条不含具体交期或价格承诺`。
pub fn audit_reply_commitments(reply: &str) -> (Vec<CommitmentWarning>, Option<String>) {
    let trimmed = reply.trim();
    if trimmed.is_empty() {
        return (Vec::new(), Some("本条不含具体交期或价格承诺".to_string()));
    }
    let lower = trimmed.to_lowercase();
    let mut warnings = Vec::new();
    let mut matched_spans: Vec<(usize, usize)> = Vec::new();
    let mut seen_phrases: HashSet<&'static str> = HashSet::new();

    for rule in COMMITMENT_RULES {
        if seen_phrases.contains(rule.phrase) {
            continue;
        }
        let Some((start, end)) = find_phrase_span(&lower, rule.phrase, rule.is_ascii) else {
            continue;
        };
        if matched_spans
            .iter()
            .any(|(s, e)| start >= *s && end <= *e)
        {
            continue;
        }
        if is_negated_before(&lower, start) {
            continue;
        }
        matched_spans.push((start, end));
        seen_phrases.insert(rule.phrase);
        warnings.push(CommitmentWarning {
            trigger_phrase: rule.phrase.to_string(),
            kind: rule.kind.to_string(),
            warning_text: rule.template.replace("{}", rule.phrase),
        });
    }

    let note = if warnings.is_empty() {
        Some("本条不含具体交期或价格承诺".to_string())
    } else {
        None
    };
    (warnings, note)
}

fn find_phrase_span(haystack_lower: &str, needle: &str, ascii_word_boundary: bool) -> Option<(usize, usize)> {
    let mut offset = 0usize;
    while let Some(rel) = haystack_lower[offset..].find(needle) {
        let start = offset + rel;
        let end = start + needle.len();
        if !ascii_word_boundary {
            return Some((start, end));
        }
        let prev_ok = haystack_lower[..start]
            .chars()
            .next_back()
            .map(|c| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(true);
        let next_ok = haystack_lower[end..]
            .chars()
            .next()
            .map(|c| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(true);
        if prev_ok && next_ok {
            return Some((start, end));
        }
        offset = start + needle.len().max(1);
    }
    None
}

fn is_negated_before(text_lower: &str, byte_pos: usize) -> bool {
    let prefix = &text_lower[..byte_pos];
    let tail: String = prefix
        .chars()
        .rev()
        .take(12)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let tail_trim = tail.trim_end();
    const NEG_SUFFIXES: &[&str] = &[
        "不", "暂不", "先不", "没法", "无法", "不能", "别", "不要", "未必", "不一定", "not", "no",
        "cannot", "can't", "don't", "won't", "never",
    ];
    for neg in NEG_SUFFIXES {
        if tail_trim.ends_with(neg) {
            return true;
        }
        if !neg.is_ascii() {
            // 例如「先不承诺今天」「不保证明天」：向前看 4 个汉字内是否紧跟否定词
            let near_cjk: String = tail_trim.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
            if near_cjk.contains("暂不") || near_cjk.contains("先不") || near_cjk.contains("无法") || near_cjk.contains("没法") {
                return true;
            }
        }
    }
    false
}

struct FulfillmentDimensionSpec {
    dimension: &'static str,
    label: &'static str,
    severity: &'static str,
    keywords: &'static [&'static str],
}

const FULFILLMENT_DIMENSIONS: &[FulfillmentDimensionSpec] = &[
    FulfillmentDimensionSpec {
        dimension: "delivery_delay",
        label: "交期与排期",
        severity: "high",
        keywords: &[
            "延期", "延误", "推迟", "逾期", "还没发", "未发货", "催货", "交期", "货期",
            "什么时候发", "什么时候到", "拖了", "本月", "尽快发", "delay", "overdue", "lead time",
            "late",
        ],
    },
    FulfillmentDimensionSpec {
        dimension: "packing_spec",
        label: "装箱尺寸与重量",
        severity: "medium",
        keywords: &[
            "装箱", "箱规", "尺寸", "毛重", "净重", "重量", "体积", "方数", "外箱", "纸箱",
            "托盘", "cbm", "packing", "carton", "dimension", "gross weight", "net weight", "weight",
        ],
    },
    FulfillmentDimensionSpec {
        dimension: "missing_media",
        label: "缺图与产品资料",
        severity: "medium",
        keywords: &[
            "缺图", "没图", "发下图片", "发几张图", "实拍", "照片", "图纸", "规格书", "说明书",
            "检测报告", "认证资料", "画册", "产品资料", "缺资料", "catalog", "datasheet",
            "drawing", "photo", "picture", "spec sheet",
        ],
    },
    FulfillmentDimensionSpec {
        dimension: "unanswered_test",
        label: "测试与样品反馈",
        severity: "medium",
        keywords: &[
            "测试", "试样", "打样", "样品", "质检", "检验", "老化", "耐压", "防水", "ip67",
            "ip68", "测试结果", "还没回", "test", "sample", "qc", "inspection", "trial",
        ],
    },
    FulfillmentDimensionSpec {
        dimension: "logistics_contact",
        label: "物流与联系方式",
        severity: "high",
        keywords: &[
            "物流", "货代", "单号", "快递", "船期", "报关", "清关", "提单", "电话打不通",
            "打不通", "联系不上", "没人接", "联系方式", "收货人", "logistics", "forwarder",
            "tracking", "customs", "phone", "unreachable",
        ],
    },
    FulfillmentDimensionSpec {
        dimension: "invoice_payment",
        label: "发票与付款",
        severity: "high",
        keywords: &[
            "发票", "开票", "额度", "税点", "增票", "普票", "付款", "打款", "尾款", "定金",
            "订金", "水单", "对账", "回款", "invoice", "payment", "deposit", "balance", "proforma",
            "t/t",
        ],
    },
];

/// 6 维确定性履约欠账扫描器（默认扫最近 150 条消息，挂载全部 `#seq_no` 并纠偏「本月/尽快」模糊交期）。
pub fn audit_fulfillment_debts(items: &[NumberedTranscriptItem]) -> Vec<FulfillmentDebtItem> {
    let mut debts = Vec::new();
    let vague_deadline_cues = ["本月", "尽快", "近期", "later this month", "soon"];

    for spec in FULFILLMENT_DIMENSIONS {
        let mut seq_nos: Vec<usize> = Vec::new();
        let mut latest_excerpt = String::new();
        let mut hit_vague = false;

        for item in items {
            let lower = item.display_text.to_lowercase();
            let kw_hit = spec.keywords.iter().any(|kw| lower.contains(kw));
            let img_hit = spec.dimension == "missing_media"
                && item.degradation == DegradationKind::ImageEncrypted;
            if kw_hit || img_hit {
                seq_nos.push(item.seq_no);
                latest_excerpt = truncate_chars(item.display_text.trim(), 56);
                if spec.dimension == "delivery_delay"
                    && vague_deadline_cues.iter().any(|v| lower.contains(v))
                {
                    hit_vague = true;
                }
            }
        }

        if seq_nos.is_empty() {
            continue;
        }
        let seq_preview: String = seq_nos
            .iter()
            .take(5)
            .map(|n| format!("#{n}"))
            .collect::<Vec<_>>()
            .join("、");
        let extra = if seq_nos.len() > 5 {
            format!(" 等 {} 处", seq_nos.len())
        } else {
            String::new()
        };
        let summary = format!(
            "{}{}：涉及{}（最新：「{}」）",
            seq_preview, extra, spec.label, latest_excerpt
        );
        let guidance = if spec.dimension == "delivery_delay" && hit_vague {
            Some(
                "检测到「本月/尽快」等模糊交期表述，回复请改为具体确认日期或明确核查节点，避免二次爽约"
                    .to_string(),
            )
        } else {
            None
        };
        debts.push(FulfillmentDebtItem {
            dimension: spec.dimension.to_string(),
            dimension_label: spec.label.to_string(),
            seq_nos,
            summary,
            severity: spec.severity.to_string(),
            guidance,
        });
    }

    debts
}

/// 一次性执行会话长窗口综合审计（跨消息报价矛盾 + 不可见引用/图片 + 6 维履约欠账 + 模糊交期定位）。
pub fn audit_session_transcript(
    session_id: &str,
    items: &[NumberedTranscriptItem],
) -> SessionSalesAuditReport {
    let (_, unseen_references) = format_numbered_transcript_for_prompt(items, 120);
    let price_conflicts = detect_cross_message_price_conflicts(items);
    let fulfillment_debts = audit_fulfillment_debts(items);
    let vague_deadline_seqs: Vec<usize> = items
        .iter()
        .filter(|it| {
            let l = it.display_text.to_lowercase();
            l.contains("本月") || l.contains("尽快") || l.contains("近期")
        })
        .map(|it| it.seq_no)
        .collect();

    SessionSalesAuditReport {
        session_id: session_id.to_string(),
        scanned_messages: items.len(),
        price_conflicts,
        unseen_references,
        fulfillment_debts,
        vague_deadline_seqs,
    }
}

/// 判断文本是否以中文为主，并为每条策略填充原生外贸双语「中文意思」字段。
pub fn compute_chinese_meaning(reply: &str, llm_meaning: Option<&str>) -> String {
    if let Some(m) = llm_meaning.map(str::trim).filter(|s| !s.is_empty()) {
        return truncate_chars(m, 200);
    }
    if is_mostly_chinese(reply) {
        "已是中文，无需翻译".to_string()
    } else {
        "外语回复（发前请核对中文大意，确保交期与价格表述准确）".to_string()
    }
}

pub fn is_mostly_chinese(text: &str) -> bool {
    let mut cjk = 0usize;
    let mut ascii_alpha = 0usize;
    for ch in text.chars() {
        if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            cjk += 1;
        } else if ch.is_ascii_alphabetic() {
            ascii_alpha += 1;
        }
    }
    if cjk == 0 && ascii_alpha > 0 {
        return false;
    }
    cjk * 3 >= ascii_alpha
}

/// 组装带风控审计和中文意思的 `ReplyStrategyOption`。
pub fn build_audited_strategy(
    strategy_id: &str,
    title: &str,
    premise: &str,
    reply: &str,
    llm_chinese_meaning: Option<&str>,
) -> ReplyStrategyOption {
    let clean_reply = reply.trim().to_string();
    let (commitment_warnings, no_commitment_note) = audit_reply_commitments(&clean_reply);
    let chinese_meaning = compute_chinese_meaning(&clean_reply, llm_chinese_meaning);
    ReplyStrategyOption {
        strategy_id: strategy_id.to_string(),
        title: title.to_string(),
        premise: premise.to_string(),
        reply: clean_reply,
        chinese_meaning,
        commitment_warnings,
        no_commitment_note,
    }
}

/// 生成底部元决策推荐顺序文案。
pub fn build_meta_recommendation(audit: &SessionSalesAuditReport) -> String {
    let mut reasons = Vec::new();
    if let Some(pc) = audit.price_conflicts.first() {
        reasons.push(format!("#{} 与 #{} 报价数字存在差异", pc.seq_a, pc.seq_b));
    }
    if let Some(ur) = audit.unseen_references.first() {
        reasons.push(format!("#{} 引用或图片记录里看不到", ur.seq_no));
    }
    if audit.fulfillment_debts.len() >= 2 {
        reasons.push(format!("累计 {} 项履约待核对欠账", audit.fulfillment_debts.len()));
    }
    if !reasons.is_empty() {
        format!(
            "建议顺序：先发「策略 2：先探底/澄清」核实{}，确认无误后再用「策略 1：直接推进」敲定下一步。",
            reasons.join("、")
        )
    } else {
        "建议顺序：当前上下文清晰，可直接发「策略 1：直接推进」；若想先留余地或确认对方节奏，先发「策略 2：先探底/澄清」。"
            .to_string()
    }
}

/// 辅助构造完整 `DualStrategyReplyBundle`，保证向后兼容 `suggested_reply` 始终填充主推回复。
pub fn finalize_dual_strategy_bundle(
    strategies: Vec<ReplyStrategyOption>,
    audit: &SessionSalesAuditReport,
    llm_meta: Option<&str>,
    sources: Vec<String>,
    source_kind: String,
) -> DualStrategyReplyBundle {
    let prefer_clarify = !audit.price_conflicts.is_empty() || !audit.unseen_references.is_empty();
    let primary_reply = if prefer_clarify {
        strategies
            .iter()
            .find(|s| s.strategy_id == "clarify_first")
            .or_else(|| strategies.first())
            .map(|s| s.reply.clone())
    } else {
        strategies.first().map(|s| s.reply.clone())
    };
    let meta_recommendation = llm_meta
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 220))
        .unwrap_or_else(|| build_meta_recommendation(audit));

    DualStrategyReplyBundle {
        suggested_reply: primary_reply,
        strategies,
        meta_recommendation: Some(meta_recommendation),
        price_conflicts: audit.price_conflicts.clone(),
        unseen_references: audit.unseen_references.clone(),
        fulfillment_debts: audit.fulfillment_debts.clone(),
        scanned_messages: audit.scanned_messages,
        sources,
        source_kind,
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let count = input.chars().count();
    if count <= max_chars {
        return input.to_string();
    }
    let prefix: String = input.chars().take(max_chars).collect();
    format!("{prefix}…")
}
