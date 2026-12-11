//! 微信 4.x 富文本 XML 只读深层解包（合并转发 `<recorditem>` 与引用回复 `<refermsg>`）。
//! 纯安全 Rust 实现，零外部 XML 依赖、零 panic 解包，支持多层嵌套转发与附件名提取。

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

/// 去掉 `<![CDATA[...]]>` 外壳并还原常见 XML 实体（先实体后 `&amp;`，支持逐层解码）。
pub fn unescape_xml_entities(input: &str) -> String {
    let mut s = strip_cdata(input);
    // 先处理常见命名与数字实体，最后把 `&amp;` 还原为 `&`，避免单次过解码
    s = s
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&#10;", "\n")
        .replace("&#13;", "\r")
        .replace("&#x20;", " ")
        .replace("&#32;", " ")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    s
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
    extract_all_blocks_with_attrs(xml, tag)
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

/// 提取所有顶层 `<tag attrs>inner</tag>` 块，返回 `(attrs, inner)`。
pub fn extract_all_blocks_with_attrs(xml: &str, tag: &str) -> Vec<(String, String)> {
    let mut results = Vec::new();
    let bytes = xml.as_bytes();
    let open_prefix = format!("<{}", tag);
    let close_token = format!("</{}>", tag);
    let mut pos = 0usize;

    while pos < xml.len() {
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
            // 自闭合标签 <tag ... />
            pos = open_end;
            continue;
        }

        // 扫描对应闭合标签，支持同名嵌套
        let mut depth = 1usize;
        let mut scan = open_end;
        let mut close_start = None;
        while scan < xml.len() {
            let next_open = xml[scan..].find(&open_prefix).map(|i| scan + i);
            let next_close = xml[scan..].find(&close_token).map(|i| scan + i);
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
    let needle = format!("{}=\"", name);
    let start = attrs.find(&needle)? + needle.len();
    let end = attrs[start..].find('"')? + start;
    Some(attrs[start..end].to_string())
}

fn strip_xml_tags(input: &str) -> String {
    let decoded = unescape_xml_entities(input);
    if !decoded.contains('<') || !decoded.contains('>') {
        return decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    let mut out = String::with_capacity(decoded.len());
    let mut in_tag = false;
    for ch in decoded.chars() {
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

fn collect_dataitems(recordinfo_xml: &str, depth: usize, out: &mut Vec<ForwardTurnItem>) {
    if depth > 3 || out.len() >= 120 {
        return;
    }
    let list_scope = extract_raw_block(recordinfo_xml, "datalist")
        .unwrap_or_else(|| recordinfo_xml.to_string());
    let blocks = extract_all_blocks_with_attrs(&list_scope, "dataitem");
    for (attrs, item_xml) in blocks {
        if out.len() >= 120 {
            break;
        }
        let datatype = extract_attr(&attrs, "datatype")
            .or_else(|| extract_tag_text(&item_xml, "datatype"))
            .unwrap_or_default();
        let sender = extract_tag_text(&item_xml, "sourcename").unwrap_or_else(|| "成员".to_string());
        let time_hint = extract_tag_text(&item_xml, "sourcetime").unwrap_or_default();
        let datadesc = extract_tag_text(&item_xml, "datadesc")
            .map(|s| strip_xml_tags(&s))
            .unwrap_or_default();
        let datatitle = extract_tag_text(&item_xml, "datatitle")
            .map(|s| strip_xml_tags(&s))
            .unwrap_or_default();
        let datafmt = extract_tag_text(&item_xml, "datafmt").unwrap_or_default();

        // 若存在嵌套 <recordxml>（合并转发里的合并转发），递归展开
        if let Some(nested_raw) = extract_raw_block(&item_xml, "recordxml") {
            let nested_unescaped = unescape_xml_entities(&nested_raw);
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
    let refer_preview = if refer_content_raw.contains("<title>") {
        extract_tag_text(&refer_content_raw, "title")
            .map(|s| strip_xml_tags(&s))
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
}
