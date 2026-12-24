//! 微信 4.x 富文本 XML 只读深层解包（合并转发 `<recorditem>` 与引用回复 `<refermsg>`）。
//! 纯安全 Rust 实现，零外部 XML 依赖、零 panic 解包，支持多层嵌套转发与附件名提取。
//! 安全防护：512 KiB 体积上限、ASCII 大小写无关拒绝 `<!DOCTYPE`/`<!ENTITY`、块数上限、单遍线性实体解码。

pub const MAX_XML_BYTES: usize = 512 * 1024;
const MAX_DATAITEM_BLOCKS: usize = 128;

fn contains_forbidden_dtd(xml: &str) -> bool {
    let bytes = xml.as_bytes();
    let mut i = 0usize;
    while let Some(rel) = bytes[i..].iter().position(|&b| b == b'<') {
        let pos = i + rel;
        let tail = &bytes[pos..];
        if tail.len() >= 9 && tail[..9].eq_ignore_ascii_case(b"<!doctype") {
            return true;
        }
        if tail.len() >= 8 && tail[..8].eq_ignore_ascii_case(b"<!entity") {
            return true;
        }
        i = pos + 1;
    }
    false
}

fn is_safe_xml(xml: &str) -> bool {
    xml.len() <= MAX_XML_BYTES && !contains_forbidden_dtd(xml)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardTurnItem {
    pub sender: String,
    pub time_hint: String,
    pub text: String,
    pub attachment: Option<String>,
    pub depth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnpackedForward {
    pub title: String,
    pub items: Vec<ForwardTurnItem>,
}

impl UnpackedForward {
    pub fn format_display(&self) -> String {
        const MAX_DISPLAY_CHARS: usize = 4000;
        let title = if self.title.trim().is_empty() {
            "聊天记录".to_string()
        } else {
            self.title.trim().to_string()
        };
        let mut out = format!("[合并转发展开·共 {} 条] {}", self.items.len(), title);
        let mut shown = 0usize;
        for item in &self.items {
            let indent = if item.depth > 0 { "  " } else { "" };
            let time_part = if item.time_hint.trim().is_empty() {
                String::new()
            } else {
                format!("[{}] ", item.time_hint.trim())
            };
            let attach_part = match item.attachment.as_deref().map(str::trim) {
                Some(att) if !att.is_empty() => format!("[附件: {}] ", att),
                _ => String::new(),
            };
            let sender = if item.sender.trim().is_empty() {
                "成员"
            } else {
                item.sender.trim()
            };
            let body = item.text.trim();
            let line = format!(
                "\n{}- {}{}: {}{}",
                indent,
                time_part,
                sender,
                attach_part,
                body
            )
            .trim_end()
            .to_string();

            if out.chars().count() + line.chars().count() > MAX_DISPLAY_CHARS {
                let remaining = self.items.len().saturating_sub(shown);
                if remaining > 0 {
                    out.push_str(&format!("\n…（其余 {} 条已省略）", remaining));
                }
                break;
            }
            out.push_str(&line);
            shown += 1;
        }
        out
    }
}

/// 去掉 `<![CDATA[...]]>` 外壳并执行单遍线性 XML 实体解码（杜绝双重解码与 11 遍堆分配）。
pub fn unescape_xml_entities(input: &str) -> String {
    let s = strip_cdata(input);
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < s.len() {
        if bytes[i] == b'&' {
            let window_end = (i + 10).min(s.len());
            if let Some(rel_semi) = bytes[i + 1..window_end].iter().position(|&b| b == b';') {
                let entity = &s[i..=i + 1 + rel_semi];
                let decoded = match entity {
                    "&lt;" => Some("<"),
                    "&gt;" => Some(">"),
                    "&quot;" => Some("\""),
                    "&apos;" => Some("'"),
                    "&#39;" => Some("'"),
                    "&#10;" => Some("\n"),
                    "&#13;" => Some("\r"),
                    "&#x20;" | "&#X20;" | "&#32;" | "&nbsp;" => Some(" "),
                    "&amp;" => Some("&"),
                    _ => None,
                };
                if let Some(rep) = decoded {
                    out.push_str(rep);
                    i += entity.len();
                    continue;
                }
            }
        }
        if let Some(ch) = s[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn strip_cdata(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<![CDATA[") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 9..];
        if let Some(end) = after.find("]]>") {
            out.push_str(&after[..end]);
            rest = &after[end + 3..];
        } else {
            out.push_str(after);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// 提取首个匹配 `<tag ...>...</tag>` 的原始内部内容（支持同名标签嵌套计数）。
pub fn extract_raw_block(xml: &str, tag: &str) -> Option<String> {
    extract_all_blocks_with_attrs(xml, tag, 1)
        .into_iter()
        .next()
        .map(|(_, inner)| inner)
}

/// 提取首个匹配 `<tag>...</tag>` 的去 CDATA/去实体后的纯文本。
pub fn extract_tag_text(xml: &str, tag: &str) -> Option<String> {
    let raw = extract_raw_block(xml, tag)?;
    let decoded = unescape_xml_entities(&raw);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// 提取所有顶层 `<tag attrs>inner</tag>` 块（受体积、DTD 与 `max_blocks` 限制），返回 `(attrs, inner)`。
pub fn extract_all_blocks_with_attrs(
    xml: &str,
    tag: &str,
    max_blocks: usize,
) -> Vec<(String, String)> {
    if max_blocks == 0 || !is_safe_xml(xml) {
        return Vec::new();
    }
    let mut results = Vec::new();
    let bytes = xml.as_bytes();
    let open_prefix = format!("<{}", tag);
    let close_token = format!("</{}>", tag);
    let mut pos = 0usize;

    while pos < xml.len() && results.len() < max_blocks {
        let Some(rel_start) = xml[pos..].find(&open_prefix) else {
            break;
        };
        let start = pos + rel_start;
        let after_name = start + open_prefix.len();
        if after_name >= xml.len() {
            break;
        }
        let next_byte = bytes[after_name];
        if next_byte != b'>' && !next_byte.is_ascii_whitespace() && next_byte != b'/' {
            pos = after_name;
            continue;
        }
        let Some(rel_gt) = xml[after_name..].find('>') else {
            break;
        };
        let open_end = after_name + rel_gt + 1;
        let attrs_raw = &xml[after_name..after_name + rel_gt];
        if attrs_raw.trim_end().ends_with('/') {
            pos = open_end;
            continue;
        }

        // 线性扫描对应闭合标签（缓存 next_close，杜绝嵌套未闭合时的 O(K*N) 退化）
        let mut depth = 1usize;
        let mut scan = open_end;
        let mut close_start = None;
        let mut cached_close = xml[scan..].find(&close_token).map(|i| scan + i);
        while scan < xml.len() {
            let next_open = xml[scan..].find(&open_prefix).map(|i| scan + i);
            let next_close = match cached_close {
                Some(c) if c >= scan => Some(c),
                _ => {
                    let found = xml[scan..].find(&close_token).map(|i| scan + i);
                    cached_close = found;
                    found
                }
            };
            match (next_open, next_close) {
                (_, None) => break,
                (Some(o), Some(c)) if o < c => {
                    let o_after = o + open_prefix.len();
                    if o_after < xml.len() {
                        let b = bytes[o_after];
                        if b == b'>' || b.is_ascii_whitespace() || b == b'/' {
                            if let Some(gt_off) = xml[o_after..].find('>') {
                                let inner_attrs = &xml[o_after..o_after + gt_off];
                                if !inner_attrs.trim_end().ends_with('/') {
                                    depth += 1;
                                }
                                scan = o_after + gt_off + 1;
                                continue;
                            }
                        }
                    }
                    scan = o_after;
                }
                (_, Some(c)) => {
                    depth -= 1;
                    if depth == 0 {
                        close_start = Some(c);
                        pos = c + close_token.len();
                        break;
                    }
                    scan = c + close_token.len();
                }
            }
        }

        if let Some(c_start) = close_start {
            results.push((attrs_raw.to_string(), xml[open_end..c_start].to_string()));
        } else {
            break;
        }
    }

    results
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let needle = format!("{}={}", name, quote);
        if let Some(pos) = attrs.find(&needle) {
            let start = pos + needle.len();
            if let Some(end_rel) = attrs[start..].find(quote) {
                let raw = &attrs[start..start + end_rel];
                let decoded = unescape_xml_entities(raw);
                let trimmed = decoded.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

/// 提取首个 `<tag ...>` 开标签或自闭合标签的属性段字符串。
pub fn extract_tag_attrs(xml: &str, tag: &str) -> Option<String> {
    if !is_safe_xml(xml) {
        return None;
    }
    let open_prefix = format!("<{}", tag);
    let bytes = xml.as_bytes();
    let mut pos = 0usize;
    while pos < xml.len() {
        let rel = xml[pos..].find(&open_prefix)?;
        let start = pos + rel;
        let after = start + open_prefix.len();
        if after >= xml.len() {
            return None;
        }
        let b = bytes[after];
        if b == b'>' || b.is_ascii_whitespace() || b == b'/' {
            let gt_rel = xml[after..].find('>')?;
            return Some(xml[after..after + gt_rel].to_string());
        }
        pos = after;
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WechatRichCard {
    pub card_kind: String,
    pub source_name: String,
    pub title: String,
    pub summary: String,
    pub url_or_meta: Option<String>,
}

impl WechatRichCard {
    pub fn format_display(&self) -> String {
        let src = self.source_name.trim();
        let title = self.title.trim();
        let summary = self.summary.trim();
        let meta = self.url_or_meta.as_deref().map(str::trim).unwrap_or("");
        match self.card_kind.as_str() {
            "miniprogram" => {
                let head = if src.is_empty() {
                    "[小程序]".to_string()
                } else {
                    format!("[小程序·{}]", src)
                };
                if !summary.is_empty() && summary != title {
                    format!("{} {} — {}", head, title, summary)
                } else {
                    format!("{} {}", head, title)
                }
            }
            "article_link" => {
                let head = if src.is_empty() {
                    "[链接]".to_string()
                } else {
                    format!("[公众号链接·{}]", src)
                };
                let mut out = format!("{} {}", head, title);
                if !summary.is_empty() && summary != title {
                    out.push_str(&format!(" — {}", summary));
                }
                if !meta.is_empty() {
                    out.push_str(&format!(" ({})", meta));
                }
                out
            }
            "video_channel" => {
                let head = if src.is_empty() {
                    "[视频号]".to_string()
                } else {
                    format!("[视频号·@{}]", src)
                };
                let body = if !summary.is_empty() { summary } else { title };
                format!("{} {}", head, body)
            }
            "transfer" => {
                let head = if src.is_empty() {
                    "[微信转账]".to_string()
                } else {
                    format!("[微信转账·{}]", src)
                };
                let body = if !summary.is_empty() { summary } else { title };
                if body.is_empty() {
                    head
                } else {
                    format!("{} {}", head, body)
                }
            }
            "location" => {
                if !summary.is_empty() && summary != title {
                    format!("[位置] {}（{}）", title, summary)
                } else {
                    format!("[位置] {}", title)
                }
            }
            "contact_card" => {
                if !summary.is_empty() && summary != title {
                    format!("[名片推荐] {}（{}）", title, summary)
                } else {
                    format!("[名片推荐] {}", title)
                }
            }
            _ => {
                if !summary.is_empty() {
                    format!("{} — {}", title, summary)
                } else {
                    title.to_string()
                }
            }
        }
    }
}

/// 解析 2026 中国微信全生态富卡片 XML（小程序 / 公众号文章与网页链接 / 视频号 / 转账备注 / 位置 / 名片）。
pub fn parse_wechat_rich_card_xml(raw_xml: &str) -> Option<WechatRichCard> {
    if !is_safe_xml(raw_xml) || !raw_xml.contains('<') {
        return None;
    }
    // 合并转发与引用回复由专用函数处理
    if raw_xml.contains("<recorditem") || raw_xml.contains("<refermsg") {
        return None;
    }

    // 1. 地理位置卡片 <location poiname="..." label="..." />
    if let Some(loc_attrs) = extract_tag_attrs(raw_xml, "location") {
        let poiname = extract_attr(&loc_attrs, "poiname").unwrap_or_default();
        let label = extract_attr(&loc_attrs, "label").unwrap_or_default();
        let x = extract_attr(&loc_attrs, "x");
        let y = extract_attr(&loc_attrs, "y");
        let title = if !poiname.is_empty() {
            poiname
        } else {
            label.clone()
        };
        if !title.is_empty() {
            let coords = match (x, y) {
                (Some(lat), Some(lng)) => Some(format!("{},{}", lat, lng)),
                _ => None,
            };
            return Some(WechatRichCard {
                card_kind: "location".to_string(),
                source_name: String::new(),
                title,
                summary: label,
                url_or_meta: coords,
            });
        }
    }

    // 2. 微信个人/企业微信名片 <msg username="..." nickname="..." alias="..." certinfo="..." />
    if let Some(msg_attrs) = extract_tag_attrs(raw_xml, "msg") {
        if let Some(nickname) = extract_attr(&msg_attrs, "nickname") {
            let alias = extract_attr(&msg_attrs, "alias").unwrap_or_default();
            let certinfo = extract_attr(&msg_attrs, "certinfo").unwrap_or_default();
            let username = extract_attr(&msg_attrs, "username");
            if !alias.is_empty() || !certinfo.is_empty() || msg_attrs.contains("bigheadimgurl") || msg_attrs.contains("antispamticket") {
                let summary = match (certinfo.is_empty(), alias.is_empty()) {
                    (false, false) => format!("{} · 微信号 {}", certinfo, alias),
                    (false, true) => certinfo,
                    (true, false) => format!("微信号 {}", alias),
                    (true, true) => String::new(),
                };
                return Some(WechatRichCard {
                    card_kind: "contact_card".to_string(),
                    source_name: String::new(),
                    title: nickname,
                    summary,
                    url_or_meta: username,
                });
            }
        }
    }

    let app_type = extract_tag_text(raw_xml, "type").unwrap_or_default();

    // 3. 微信转账 / 红包凭证备注 <wcpayinfo>
    if raw_xml.contains("<wcpayinfo") || app_type == "2000" || app_type == "2001" {
        let pay_scope = extract_raw_block(raw_xml, "wcpayinfo").unwrap_or_else(|| raw_xml.to_string());
        let feedesc = extract_tag_text(&pay_scope, "feedesc").unwrap_or_default();
        let memo = extract_tag_text(&pay_scope, "pay_memo")
            .or_else(|| extract_tag_text(&pay_scope, "receivertitle"))
            .or_else(|| extract_tag_text(&pay_scope, "sendertitle"))
            .or_else(|| extract_tag_text(raw_xml, "des"))
            .unwrap_or_default();
        let title = extract_tag_text(raw_xml, "title").unwrap_or_else(|| "微信转账".to_string());
        if !feedesc.is_empty() || !memo.is_empty() {
            return Some(WechatRichCard {
                card_kind: "transfer".to_string(),
                source_name: feedesc,
                title: strip_xml_tags(&title),
                summary: strip_xml_tags(&memo),
                url_or_meta: extract_tag_text(&pay_scope, "transferid"),
            });
        }
    }

    // 4. 微信视频号卡片 <finderFeed>
    if raw_xml.contains("<finderFeed") || app_type == "51" {
        let feed_scope = extract_raw_block(raw_xml, "finderFeed").unwrap_or_else(|| raw_xml.to_string());
        let nickname = extract_tag_text(&feed_scope, "nickname")
            .or_else(|| extract_tag_text(raw_xml, "sourcedisplayname"))
            .unwrap_or_default();
        let desc = extract_tag_text(&feed_scope, "desc")
            .or_else(|| extract_tag_text(raw_xml, "title"))
            .unwrap_or_default();
        if !nickname.is_empty() || !desc.is_empty() {
            return Some(WechatRichCard {
                card_kind: "video_channel".to_string(),
                source_name: strip_xml_tags(&nickname),
                title: strip_xml_tags(&desc),
                summary: strip_xml_tags(&desc),
                url_or_meta: extract_tag_text(&feed_scope, "objectId"),
            });
        }
    }

    // 5. 微信小程序卡片 <weappinfo> / type=33|36
    if raw_xml.contains("<weappinfo") || app_type == "33" || app_type == "36" {
        let weapp_scope = extract_raw_block(raw_xml, "weappinfo").unwrap_or_default();
        let source_name = extract_tag_text(raw_xml, "sourcedisplayname")
            .or_else(|| extract_tag_text(&weapp_scope, "appname"))
            .or_else(|| extract_tag_text(&weapp_scope, "weappiconurl").map(|_| "微信小程序".to_string()))
            .unwrap_or_default();
        let title = extract_tag_text(raw_xml, "title")
            .map(|s| strip_xml_tags(&s))
            .unwrap_or_default();
        let des = extract_tag_text(raw_xml, "des")
            .map(|s| strip_xml_tags(&s))
            .unwrap_or_default();
        let pagepath = extract_tag_text(&weapp_scope, "pagepath");
        if !title.is_empty() || !source_name.is_empty() {
            return Some(WechatRichCard {
                card_kind: "miniprogram".to_string(),
                source_name: strip_xml_tags(&source_name),
                title: if title.is_empty() { source_name.clone() } else { title },
                summary: des,
                url_or_meta: pagepath,
            });
        }
    }

    // 6. 公众号文章与外部网页链接卡片 <appmsg> + <url> / type=5
    if app_type == "5" || (raw_xml.contains("<appmsg") && raw_xml.contains("<url>")) {
        let title = extract_tag_text(raw_xml, "title")
            .map(|s| strip_xml_tags(&s))
            .unwrap_or_default();
        let des = extract_tag_text(raw_xml, "des")
            .map(|s| strip_xml_tags(&s))
            .unwrap_or_default();
        let source_name = extract_tag_text(raw_xml, "sourcedisplayname")
            .or_else(|| extract_tag_text(raw_xml, "appname"))
            .map(|s| strip_xml_tags(&s))
            .unwrap_or_default();
        let url = extract_tag_text(raw_xml, "url")
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"));
        if !title.is_empty() && (url.is_some() || app_type == "5") {
            return Some(WechatRichCard {
                card_kind: "article_link".to_string(),
                source_name,
                title,
                summary: des,
                url_or_meta: url,
            });
        }
    }

    None
}

/// 剥离真实 `<...>` 标签并折叠空白（不再二次解码实体，避免 `&amp;lt;dataitem&amp;gt;` 被双重解码后吞掉）。
fn strip_xml_tags(input: &str) -> String {
    if !input.contains('<') || !input.contains('>') {
        return input.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_tag_plain_text(xml: &str, tag: &str) -> Option<String> {
    let raw = extract_raw_block(xml, tag)?;
    let no_cdata = strip_cdata(&raw);
    let no_tags = strip_xml_tags(&no_cdata);
    let decoded = unescape_xml_entities(&no_tags);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn collect_dataitems(recordinfo_xml: &str, depth: usize, out: &mut Vec<ForwardTurnItem>) {
    if depth > 3 || out.len() >= 120 || !is_safe_xml(recordinfo_xml) {
        return;
    }
    let list_scope = extract_raw_block(recordinfo_xml, "datalist")
        .unwrap_or_else(|| recordinfo_xml.to_string());
    let blocks = extract_all_blocks_with_attrs(&list_scope, "dataitem", MAX_DATAITEM_BLOCKS);
    for (attrs, item_xml) in blocks {
        if out.len() >= 120 {
            break;
        }
        let datatype = extract_attr(&attrs, "datatype")
            .or_else(|| extract_tag_text(&item_xml, "datatype"))
            .unwrap_or_default();
        let sender = extract_tag_text(&item_xml, "sourcename").unwrap_or_else(|| "成员".to_string());
        let time_hint = extract_tag_text(&item_xml, "sourcetime").unwrap_or_default();
        let datadesc = extract_tag_plain_text(&item_xml, "datadesc").unwrap_or_default();
        let datatitle = extract_tag_plain_text(&item_xml, "datatitle").unwrap_or_default();
        let datafmt = extract_tag_text(&item_xml, "datafmt").unwrap_or_default();

        // 若存在嵌套 <recordxml>（合并转发里的合并转发），递归展开
        if let Some(nested_raw) = extract_raw_block(&item_xml, "recordxml") {
            let nested_unescaped = unescape_xml_entities(&nested_raw);
            if !is_safe_xml(&nested_unescaped) {
                continue;
            }
            let nested_title = extract_tag_text(&nested_unescaped, "title")
                .or_else(|| (!datatitle.is_empty()).then_some(datatitle.clone()))
                .unwrap_or_else(|| "嵌套聊天记录".to_string());
            out.push(ForwardTurnItem {
                sender: sender.clone(),
                time_hint: time_hint.clone(),
                text: format!("[嵌套转发] {}", nested_title),
                attachment: None,
                depth,
            });
            collect_dataitems(&nested_unescaped, depth + 1, out);
            continue;
        }

        let attachment = if !datatitle.is_empty() && datatitle != datadesc {
            if !datafmt.is_empty()
                && !datatitle
                    .to_ascii_lowercase()
                    .ends_with(&format!(".{}", datafmt.to_ascii_lowercase()))
                && datatype == "8"
            {
                Some(format!("{}.{}", datatitle, datafmt))
            } else {
                Some(datatitle.clone())
            }
        } else {
            match datatype.as_str() {
                "2" => Some("图片".to_string()),
                "3" => Some("语音".to_string()),
                "4" => Some("视频".to_string()),
                "8" => (!datatitle.is_empty()).then_some(datatitle.clone()),
                _ => None,
            }
        };

        let text = if !datadesc.is_empty() {
            datadesc
        } else if attachment.is_some() {
            String::new()
        } else {
            datatitle
        };

        if !text.is_empty() || attachment.is_some() {
            out.push(ForwardTurnItem {
                sender,
                time_hint,
                text,
                attachment,
                depth,
            });
        }
    }
}

/// 深层解包微信合并转发 `<recorditem>`（支持 CDATA / HTML 转义 / 嵌套 `<recordxml>`）。
/// 仅当成功解出至少 1 条 `<dataitem>` 时返回 `Some`，否则返回 `None` 走优雅降级摘要。
pub fn parse_merged_forward_xml(raw_xml: &str) -> Option<UnpackedForward> {
    if !is_safe_xml(raw_xml) {
        return None;
    }
    if !raw_xml.contains("recorditem")
        && !raw_xml.contains("recordinfo")
        && !raw_xml.contains("dataitem")
    {
        return None;
    }

    // 先取外层标题（避开 recorditem 内部子项）
    let outer_prefix = raw_xml
        .find("<recorditem")
        .map(|i| &raw_xml[..i])
        .unwrap_or(raw_xml);
    let outer_title = extract_tag_text(outer_prefix, "title");

    let record_inner = if let Some(ri) = extract_raw_block(raw_xml, "recorditem") {
        let mut s = unescape_xml_entities(&ri);
        // 部分微信客户端会对 recordinfo 做双重转义，检测未展开时再解码一次
        if !s.contains("<dataitem") && s.contains("&lt;dataitem") {
            s = unescape_xml_entities(&s);
        }
        s
    } else {
        let mut s = unescape_xml_entities(raw_xml);
        if !s.contains("<dataitem") && s.contains("&lt;dataitem") {
            s = unescape_xml_entities(&s);
        }
        s
    };
    if !is_safe_xml(&record_inner) {
        return None;
    }

    let recordinfo_scope = extract_raw_block(&record_inner, "recordinfo").unwrap_or(record_inner);
    let inner_title = recordinfo_scope
        .find("<datalist")
        .map(|i| &recordinfo_scope[..i])
        .and_then(|hdr| extract_tag_text(hdr, "title"));

    let mut items = Vec::new();
    collect_dataitems(&recordinfo_scope, 0, &mut items);
    if items.is_empty() {
        return None;
    }

    let title = outer_title
        .or(inner_title)
        .unwrap_or_else(|| "聊天记录".to_string());
    Some(UnpackedForward { title, items })
}

/// 解包微信引用回复（`local_type` 子类型 `57` / `<refermsg>`），返回 `(回复正文, 被引用人, 被引用摘要)`。
pub fn parse_quote_xml(raw_xml: &str) -> Option<(String, String, String)> {
    if !is_safe_xml(raw_xml) {
        return None;
    }
    let refer_pos = raw_xml.find("<refermsg")?;
    let refer_block = extract_raw_block(raw_xml, "refermsg")?;
    let outer_scope = &raw_xml[..refer_pos];
    let outer_title = extract_tag_text(outer_scope, "title")
        .map(|s| strip_xml_tags(&s))
        .unwrap_or_default();
    let displayname = extract_tag_text(&refer_block, "displayname")
        .map(|s| strip_xml_tags(&s))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "群成员".to_string());
    let refer_content_raw = extract_raw_block(&refer_block, "content")
        .map(|s| unescape_xml_entities(&s))
        .unwrap_or_default();
    let refer_preview = if is_safe_xml(&refer_content_raw) && refer_content_raw.contains("<title>") {
        extract_tag_plain_text(&refer_content_raw, "title")
            .unwrap_or_else(|| strip_xml_tags(&refer_content_raw))
    } else {
        strip_xml_tags(&refer_content_raw)
    };
    if outer_title.is_empty() && refer_preview.is_empty() {
        return None;
    }
    Some((outer_title, displayname, refer_preview))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_nested_recorditem_and_attachments() {
        let xml = r#"<msg><appmsg><title>Grace Qian和潘立锋的聊天记录</title><type>19</type><recorditem><![CDATA[<recordinfo><title>Grace Qian和潘立锋的聊天记录</title><datalist count="3"><dataitem datatype="1"><sourcename>Grace Qian</sourcename><sourcetime>12-07 13:40</sourcetime><datadesc>中企动力给了 49,980 元五年的方案</datadesc></dataitem><dataitem datatype="8"><sourcename>潘立锋</sourcename><sourcetime>12-07 13:45</sourcetime><datatitle>军创报价对比.xlsx</datatitle><datafmt>xlsx</datafmt><datadesc>发你参考</datadesc></dataitem><dataitem datatype="17"><sourcename>潘立锋</sourcename><sourcetime>12-07 13:50</sourcetime><recordxml><recordinfo><title>内部核价沟通</title><datalist count="1"><dataitem datatype="1"><sourcename>财务</sourcename><sourcetime>12-07 12:10</sourcetime><datadesc>最低底价 2.8 万</datadesc></dataitem></datalist></recordinfo></recordxml></dataitem></datalist></recordinfo>]]></recorditem></appmsg></msg>"#;
        let unpacked = parse_merged_forward_xml(xml).expect("must unpack");
        assert_eq!(unpacked.title, "Grace Qian和潘立锋的聊天记录");
        assert_eq!(unpacked.items.len(), 4);
        let formatted = unpacked.format_display();
        assert!(formatted.starts_with("[合并转发展开·共 4 条] Grace Qian和潘立锋的聊天记录"));
        assert!(formatted.contains("Grace Qian: 中企动力给了 49,980 元五年的方案"));
        assert!(formatted.contains("[附件: 军创报价对比.xlsx]"));
        assert!(formatted.contains("财务: 最低底价 2.8 万"));
    }

    #[test]
    fn keeps_none_for_title_only_recorditem() {
        let xml = "<recorditem><title>供应商议价纪要</title></recorditem>";
        assert!(parse_merged_forward_xml(xml).is_none());
    }

    #[test]
    fn parses_quote_refermsg_xml() {
        let xml = r#"<msg><appmsg><title>同意按周四节点执行</title><type>57</type><refermsg><type>1</type><displayname>王总</displayname><content>请周四 17:00 前发盖章版合同</content></refermsg></appmsg></msg>"#;
        let (outer, sender, preview) = parse_quote_xml(xml).expect("quote parsed");
        assert_eq!(outer, "同意按周四节点执行");
        assert_eq!(sender, "王总");
        assert_eq!(preview, "请周四 17:00 前发盖章版合同");
    }

    #[test]
    fn rejects_oversized_dtd_caps_blocks_and_avoids_double_decode() {
        let huge = format!("<recorditem>{}</recorditem>", "<dataitem>".repeat(60_000));
        assert!(huge.len() > MAX_XML_BYTES);
        let t0 = std::time::Instant::now();
        assert!(parse_merged_forward_xml(&huge).is_none());
        assert!(t0.elapsed().as_millis() < 50);

        let dtd = "<!DOCTYPE foo [<!ENTITY xxe SYSTEM 'file:///etc/passwd'>]><recorditem></recorditem>";
        assert!(parse_merged_forward_xml(dtd).is_none());
        let entity_upper = "<!entity a 'b'><msg><appmsg><title>x</title></appmsg></msg>";
        assert!(parse_wechat_rich_card_xml(entity_upper).is_none());

        let many = format!(
            "<recordinfo><datalist>{}</datalist></recordinfo>",
            "<dataitem><datadesc>hi</datadesc></dataitem>".repeat(1000)
        );
        let blocks = extract_all_blocks_with_attrs(&many, "dataitem", 128);
        assert_eq!(blocks.len(), 128);

        assert_eq!(
            unescape_xml_entities("&amp;lt;dataitem&amp;gt;"),
            "&lt;dataitem&gt;"
        );
        let literal_xml = "<recorditem><![CDATA[<recordinfo><datalist><dataitem><sourcename>A</sourcename><datadesc>&amp;lt;dataitem&amp;gt;</datadesc></dataitem></datalist></recordinfo>]]></recorditem>";
        let unpacked = parse_merged_forward_xml(literal_xml).expect("literal unpacked");
        assert_eq!(unpacked.items[0].text, "<dataitem>");
    }
}
