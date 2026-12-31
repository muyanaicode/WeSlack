//! 微信 4.x 本地图片只读解密与缓存（V2 `.dat` AES-128-ECB + XOR + `wxgf` 首帧转 JPG）。
//!
//! 严守安全红线：
//! - 仅只读解析本机磁盘文件，绝不附加微信进程、不读内存、不触碰微信数据库或界面；
//! - 解密后的图片以 `0600` 权限缓存至 WeSlack 私有数据目录，不外传；
//! - 纯安全 Rust 实现 RFC-1321 MD5 与 FIPS-197 AES-128，零外部加密 crate 依赖，支持完全离线编译。

use crate::security::{read_file_capped, sniff_media_ext, write_secure_file, MediaSniffKind};
use chrono::{Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

pub const MAX_MEDIA_BYTES: usize = 25 * 1024 * 1024;
const V2_HEADER: &[u8; 6] = b"\x07\x08V2\x08\x07";
const MATCH_BEFORE_SECS: i64 = 120;
const MATCH_AFTER_SECS: i64 = 420;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecryptedMediaItem {
    pub message_id: String,
    pub path: String,
    pub ext: String,
}

#[derive(Debug, Clone, Copy)]
pub struct WechatV2Key {
    pub aes_key: [u8; 16],
    pub xor_key: u8,
}

/// RFC-1321 MD5（16 字节原始摘要），用于会话目录哈希与 V2 媒体密钥派生。
pub fn md5_bytes(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee,
        0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
        0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be,
        0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa,
        0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
        0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c,
        0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
        0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05,
        0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039,
        0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1,
        0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, slot) in m.iter_mut().enumerate() {
            let o = i * 4;
            *slot = u32::from_le_bytes([chunk[o], chunk[o + 1], chunk[o + 2], chunk[o + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

pub fn md5_hex(input: &[u8]) -> String {
    let digest = md5_bytes(input);
    let mut out = String::with_capacity(32);
    for b in digest {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

const INV_SBOX: [u8; 256] = [
    0x52, 0x09, 0x6a, 0xd5, 0x30, 0x36, 0xa5, 0x38, 0xbf, 0x40, 0xa3, 0x9e, 0x81, 0xf3, 0xd7, 0xfb,
    0x7c, 0xe3, 0x39, 0x82, 0x9b, 0x2f, 0xff, 0x87, 0x34, 0x8e, 0x43, 0x44, 0xc4, 0xde, 0xe9, 0xcb,
    0x54, 0x7b, 0x94, 0x32, 0xa6, 0xc2, 0x23, 0x3d, 0xee, 0x4c, 0x95, 0x0b, 0x42, 0xfa, 0xc3, 0x4e,
    0x08, 0x2e, 0xa1, 0x66, 0x28, 0xd9, 0x24, 0xb2, 0x76, 0x5b, 0xa2, 0x49, 0x6d, 0x8b, 0xd1, 0x25,
    0x72, 0xf8, 0xf6, 0x64, 0x86, 0x68, 0x98, 0x16, 0xd4, 0xa4, 0x5c, 0xcc, 0x5d, 0x65, 0xb6, 0x92,
    0x6c, 0x70, 0x48, 0x50, 0xfd, 0xed, 0xb9, 0xda, 0x5e, 0x15, 0x46, 0x57, 0xa7, 0x8d, 0x9d, 0x84,
    0x90, 0xd8, 0xab, 0x00, 0x8c, 0xbc, 0xd3, 0x0a, 0xf7, 0xe4, 0x58, 0x05, 0xb8, 0xb3, 0x45, 0x06,
    0xd0, 0x2c, 0x1e, 0x8f, 0xca, 0x3f, 0x0f, 0x02, 0xc1, 0xaf, 0xbd, 0x03, 0x01, 0x13, 0x8a, 0x6b,
    0x3a, 0x91, 0x11, 0x41, 0x4f, 0x67, 0xdc, 0xea, 0x97, 0xf2, 0xcf, 0xce, 0xf0, 0xb4, 0xe6, 0x73,
    0x96, 0xac, 0x74, 0x22, 0xe7, 0xad, 0x35, 0x85, 0xe2, 0xf9, 0x37, 0xe8, 0x1c, 0x75, 0xdf, 0x6e,
    0x47, 0xf1, 0x1a, 0x71, 0x1d, 0x29, 0xc5, 0x89, 0x6f, 0xb7, 0x62, 0x0e, 0xaa, 0x18, 0xbe, 0x1b,
    0xfc, 0x56, 0x3e, 0x4b, 0xc6, 0xd2, 0x79, 0x20, 0x9a, 0xdb, 0xc0, 0xfe, 0x78, 0xcd, 0x5a, 0xf4,
    0x1f, 0xdd, 0xa8, 0x33, 0x88, 0x07, 0xc7, 0x31, 0xb1, 0x12, 0x10, 0x59, 0x27, 0x80, 0xec, 0x5f,
    0x60, 0x51, 0x7f, 0xa9, 0x19, 0xb5, 0x4a, 0x0d, 0x2d, 0xe5, 0x7a, 0x9f, 0x93, 0xc9, 0x9c, 0xef,
    0xa0, 0xe0, 0x3b, 0x4d, 0xae, 0x2a, 0xf5, 0xb0, 0xc8, 0xeb, 0xbb, 0x3c, 0x83, 0x53, 0x99, 0x61,
    0x17, 0x2b, 0x04, 0x7e, 0xba, 0x77, 0xd6, 0x26, 0xe1, 0x69, 0x14, 0x63, 0x55, 0x21, 0x0c, 0x7d,
];

const RCON: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];

fn expand_key_128(key: &[u8; 16]) -> [[u8; 16]; 11] {
    let mut w = [0u8; 176];
    w[..16].copy_from_slice(key);
    for i in 4..44 {
        let prev = (i - 1) * 4;
        let mut t = [w[prev], w[prev + 1], w[prev + 2], w[prev + 3]];
        if i % 4 == 0 {
            t = [
                SBOX[t[1] as usize] ^ RCON[i / 4 - 1],
                SBOX[t[2] as usize],
                SBOX[t[3] as usize],
                SBOX[t[0] as usize],
            ];
        }
        let back = (i - 4) * 4;
        let dst = i * 4;
        for k in 0..4 {
            w[dst + k] = w[back + k] ^ t[k];
        }
    }
    let mut rks = [[0u8; 16]; 11];
    for (r, slot) in rks.iter_mut().enumerate() {
        slot.copy_from_slice(&w[r * 16..(r + 1) * 16]);
    }
    rks
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    p
}

fn add_round_key(state: &mut [u8; 16], rk: &[u8; 16]) {
    for (s, k) in state.iter_mut().zip(rk.iter()) {
        *s ^= *k;
    }
}

fn inv_shift_rows(s: &mut [u8; 16]) {
    let t = s[13];
    s[13] = s[9];
    s[9] = s[5];
    s[5] = s[1];
    s[1] = t;

    s.swap(2, 10);
    s.swap(6, 14);

    let t3 = s[3];
    s[3] = s[7];
    s[7] = s[11];
    s[11] = s[15];
    s[15] = t3;
}

fn inv_sub_bytes(s: &mut [u8; 16]) {
    for b in s.iter_mut() {
        *b = INV_SBOX[*b as usize];
    }
}

fn inv_mix_columns(s: &mut [u8; 16]) {
    for col in 0..4 {
        let i = col * 4;
        let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
        s[i] = gf_mul(a0, 14) ^ gf_mul(a1, 11) ^ gf_mul(a2, 13) ^ gf_mul(a3, 9);
        s[i + 1] = gf_mul(a0, 9) ^ gf_mul(a1, 14) ^ gf_mul(a2, 11) ^ gf_mul(a3, 13);
        s[i + 2] = gf_mul(a0, 13) ^ gf_mul(a1, 9) ^ gf_mul(a2, 14) ^ gf_mul(a3, 11);
        s[i + 3] = gf_mul(a0, 11) ^ gf_mul(a1, 13) ^ gf_mul(a2, 9) ^ gf_mul(a3, 14);
    }
}

/// FIPS-197 标准 AES-128 单块解密（ECB 基础原语）。
pub fn aes128_decrypt_block(block: &[u8; 16], key: &[u8; 16]) -> [u8; 16] {
    let rks = expand_key_128(key);
    let mut state = *block;
    add_round_key(&mut state, &rks[10]);
    for r in (1..=9).rev() {
        inv_shift_rows(&mut state);
        inv_sub_bytes(&mut state);
        add_round_key(&mut state, &rks[r]);
        inv_mix_columns(&mut state);
    }
    inv_shift_rows(&mut state);
    inv_sub_bytes(&mut state);
    add_round_key(&mut state, &rks[0]);
    state
}

/// 按 macOS 微信 4.x V2 `.dat` 公开容器格式解密字节流。
pub fn decrypt_v2_dat_bytes(
    raw: &[u8],
    aes_key: &[u8; 16],
    xor_key: u8,
) -> Option<(Vec<u8>, &'static str)> {
    if raw.len() > MAX_MEDIA_BYTES || raw.len() < 15 || &raw[0..6] != V2_HEADER {
        return None;
    }
    let aes_size = u32::from_le_bytes([raw[6], raw[7], raw[8], raw[9]]) as usize;
    let xor_size = u32::from_le_bytes([raw[10], raw[11], raw[12], raw[13]]) as usize;
    if aes_size % 16 != 0 {
        return None;
    }
    let total_expected = aes_size.checked_add(xor_size)?;
    if total_expected > MAX_MEDIA_BYTES {
        return None;
    }
    let body = &raw[15..];
    let gap = body.len().checked_sub(total_expected)?;

    let mut out = Vec::with_capacity(total_expected);
    for chunk in body[..aes_size].chunks_exact(16) {
        let mut blk = [0u8; 16];
        blk.copy_from_slice(chunk);
        out.extend_from_slice(&aes128_decrypt_block(&blk, aes_key));
    }
    for &b in &body[aes_size + gap..] {
        out.push(b ^ xor_key);
    }

    match sniff_media_ext(&out) {
        MediaSniffKind::Jpeg => {
            if let Some(pos) = out.windows(2).rposition(|w| w == [0xff, 0xd9]) {
                out.truncate(pos + 2);
            }
            return Some((out, "jpg"));
        }
        MediaSniffKind::Png => {
            if let Some(pos) = out.windows(4).position(|w| w == b"IEND") {
                let end = (pos + 8).min(out.len());
                out.truncate(end);
            }
            return Some((out, "png"));
        }
        MediaSniffKind::Gif => return Some((out, "gif")),
        MediaSniffKind::Webp => return Some((out, "webp")),
        _ => {}
    }
    if out.len() >= 8 && &out[0..4] == b"wxgf" {
        return Some((out, "wxgf"));
    }
    None
}

fn wechat_documents_dir() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("WESLACK_WECHAT_DOCUMENTS_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_dir() {
                return Some(p);
            }
            return None;
        }
    }
    let home = std::env::var("HOME").ok()?;
    let p = PathBuf::from(home).join("Library/Containers/com.tencent.xinWeChat/Data/Documents");
    if p.is_dir() {
        Some(p)
    } else {
        None
    }
}

fn strip_account_hex_suffix(wxid: &str) -> String {
    let trimmed = wxid.trim();
    if let Some((prefix, suffix)) = trimmed.rsplit_once('_') {
        if suffix.len() == 4 && suffix.chars().all(|c| c.is_ascii_hexdigit()) {
            return prefix.to_string();
        }
    }
    trimmed.to_string()
}

/// 从本机只读目录派生 V2 `.dat` 图片解密参数（支持环境变量覆盖以便测试隔离）。
pub fn derive_local_wechat_v2_key() -> Option<WechatV2Key> {
    let docs = wechat_documents_dir()?;
    let mut wxid = String::new();

    let cfg_path = std::env::var("WESLACK_VAULT_CONFIG")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| PathBuf::from(h).join(".config/wechat-local-vault.json"))
        });

    let mut cached_uin = String::new();
    if let Some(cfg) = cfg_path {
        if let Ok(raw) = fs::read_to_string(&cfg) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(w) = val.get("wxid").and_then(|v| v.as_str()) {
                    wxid = w.trim().to_string();
                }
                let u_opt = val
                    .get("uin")
                    .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())));
                if let Some(u) = u_opt {
                    let trimmed = u.trim();
                    if !trimmed.is_empty() && trimmed != "0" && trimmed.chars().all(|c| c.is_ascii_digit()) {
                        cached_uin = trimmed.to_string();
                    }
                }
            }
        }
    }

    if wxid.is_empty() {
        let xfiles = docs.join("xwechat_files");
        if let Ok(entries) = fs::read_dir(&xfiles) {
            let mut dirs: Vec<String> = entries
                .flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|name| name != "all_users" && name != "Backup" && !name.starts_with('.'))
                .collect();
            dirs.sort();
            if let Some(first) = dirs.first() {
                wxid = first.clone();
            }
        }
    }
    if wxid.is_empty() {
        return None;
    }
    let clean_wxid = strip_account_hex_suffix(&wxid);

    let uin = if !cached_uin.is_empty() {
        cached_uin
    } else {
        let kv_dir = docs.join("app_data/net/kvcomm");
        let mut uins: BTreeSet<String> = BTreeSet::new();
        if let Ok(entries) = fs::read_dir(&kv_dir) {
            for entry in entries.flatten() {
                let Some(name) = entry.file_name().into_string().ok() else {
                    continue;
                };
                if let Some(rest) = name.strip_prefix("key_") {
                    if let Some((digits, _)) = rest.split_once('_') {
                        if !digits.is_empty()
                            && digits != "0"
                            && digits.chars().all(|c| c.is_ascii_digit())
                        {
                            uins.insert(digits.to_string());
                        }
                    }
                }
            }
        }
        uins.into_iter().next()?
    };
    let uin_num: u64 = uin.parse().ok()?;
    let hex = md5_hex(format!("{uin}{clean_wxid}").as_bytes());
    let mut aes_key = [0u8; 16];
    aes_key.copy_from_slice(&hex.as_bytes()[..16]);
    Some(WechatV2Key {
        aes_key,
        xor_key: (uin_num & 0xff) as u8,
    })
}

fn find_ffmpeg_bin() -> Option<PathBuf> {
    for candidate in ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/usr/bin/ffmpeg"] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let p = dir.join("ffmpeg");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn select_best_wxgf_hevc_stream(wxgf_bytes: &[u8]) -> Option<&[u8]> {
    const VPS_MARKER: [u8; 5] = [0, 0, 0, 1, 0x40];
    let mut vps_offsets = Vec::new();
    let mut pos = 0usize;
    while pos + VPS_MARKER.len() <= wxgf_bytes.len() {
        if let Some(rel) = wxgf_bytes[pos..]
            .windows(VPS_MARKER.len())
            .position(|w| w == VPS_MARKER)
        {
            let idx = pos + rel;
            vps_offsets.push(idx);
            pos = idx + VPS_MARKER.len();
        } else {
            break;
        }
    }
    if vps_offsets.len() >= 2 {
        let mut best: Option<&[u8]> = None;
        for (i, &start) in vps_offsets.iter().enumerate() {
            let end = vps_offsets.get(i + 1).copied().unwrap_or(wxgf_bytes.len());
            let seg = &wxgf_bytes[start..end];
            if best.map(|b| seg.len() > b.len()).unwrap_or(true) {
                best = Some(seg);
            }
        }
        return best;
    }
    if let Some(&start) = vps_offsets.first() {
        return Some(&wxgf_bytes[start..]);
    }
    let start = wxgf_bytes.windows(4).position(|w| w == [0, 0, 0, 1])?;
    Some(&wxgf_bytes[start..])
}

fn transcode_wxgf_to_jpg(wxgf_bytes: &[u8], out_jpg: &Path) -> bool {
    if wxgf_bytes.len() > MAX_MEDIA_BYTES {
        return false;
    }
    let Some(hevc_stream) = select_best_wxgf_hevc_stream(wxgf_bytes) else {
        return false;
    };
    let Some(ffmpeg) = find_ffmpeg_bin() else {
        return false;
    };
    let tmp_hevc = out_jpg.with_extension("tmp.hevc");
    if write_secure_file(&tmp_hevc, hevc_stream).is_err() {
        return false;
    }
    let ok = Command::new(ffmpeg)
        .args([
            "-nostdin",
            "-protocol_whitelist",
            "file",
            "-y",
            "-loglevel",
            "error",
            "-f",
            "hevc",
            "-i",
        ])
        .arg(&tmp_hevc)
        .args(["-frames:v", "1", "-q:v", "2"])
        .arg(out_jpg)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let _ = fs::remove_file(&tmp_hevc);
    if !ok {
        return false;
    }
    read_file_capped(out_jpg, MAX_MEDIA_BYTES, true)
        .map(|bytes| sniff_media_ext(&bytes) == MediaSniffKind::Jpeg)
        .unwrap_or(false)
}

fn month_keys_for_ts(ts: i64) -> Vec<String> {
    let mut months = Vec::new();
    for delta in [0i64, -86400, 86400] {
        let t = ts.saturating_add(delta);
        let formatted = Local
            .timestamp_opt(t, 0)
            .single()
            .map(|d| d.format("%Y-%m").to_string())
            .or_else(|| {
                Utc.timestamp_opt(t, 0)
                    .single()
                    .map(|d| d.format("%Y-%m").to_string())
            });
        if let Some(m) = formatted {
            if !months.contains(&m) {
                months.push(m);
            }
        }
    }
    months
}

fn stem_and_variant(file_name: &str) -> Option<(String, char)> {
    if let Some(s) = file_name.strip_suffix("_h.dat") {
        return Some((s.to_string(), 'h'));
    }
    if let Some(s) = file_name.strip_suffix("_t.dat") {
        return Some((s.to_string(), 't'));
    }
    if let Some(s) = file_name.strip_suffix(".dat") {
        return Some((s.to_string(), 'f'));
    }
    None
}

fn file_earliest_ts(path: &Path) -> Option<i64> {
    let meta = fs::metadata(path).ok()?;
    let mut best: Option<i64> = None;
    if let Ok(modified) = meta.modified() {
        if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
            let secs = dur.as_secs() as i64;
            best = Some(best.map_or(secs, |b| b.min(secs)));
        }
    }
    if let Ok(created) = meta.created() {
        if let Ok(dur) = created.duration_since(UNIX_EPOCH) {
            let secs = dur.as_secs() as i64;
            if secs > 0 {
                best = Some(best.map_or(secs, |b| b.min(secs)));
            }
        }
    }
    best
}

struct StemCandidate {
    stem_key: String,
    stem: String,
    anchor_ts: i64,
    best_variant: char,
    best_path: PathBuf,
}

fn collect_stem_candidates(docs: &Path, chat_hash: &str, months: &BTreeSet<String>) -> Vec<StemCandidate> {
    let xfiles = docs.join("xwechat_files");
    let Ok(accounts) = fs::read_dir(&xfiles) else {
        return Vec::new();
    };
    let mut grouped: BTreeMap<String, (String, Vec<(char, PathBuf, i64)>)> = BTreeMap::new();
    for acc in accounts.flatten() {
        if !acc.path().is_dir() {
            continue;
        }
        for month in months {
            let img_dir = acc
                .path()
                .join("msg/attach")
                .join(chat_hash)
                .join(month)
                .join("Img");
            let Ok(entries) = fs::read_dir(&img_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let Some((stem, variant)) = stem_and_variant(fname) else {
                    continue;
                };
                let Some(ts) = file_earliest_ts(&path) else {
                    continue;
                };
                let stem_key = format!("{}:{}", img_dir.display(), stem);
                grouped
                    .entry(stem_key)
                    .or_insert_with(|| (stem, Vec::new()))
                    .1
                    .push((variant, path, ts));
            }
        }
    }

    let mut out = Vec::with_capacity(grouped.len());
    for (stem_key, (stem, variants)) in grouped {
        let Some(anchor_ts) = variants.iter().map(|(_, _, ts)| *ts).min() else {
            continue;
        };
        let picked = variants
            .iter()
            .find(|(v, p, _)| *v == 'h' && p.metadata().map(|m| m.len() > 15).unwrap_or(false))
            .or_else(|| {
                variants
                    .iter()
                    .find(|(v, p, _)| *v == 'f' && p.metadata().map(|m| m.len() > 15).unwrap_or(false))
            })
            .or_else(|| variants.first());
        if let Some((variant, path, _)) = picked {
            out.push(StemCandidate {
                stem_key,
                stem,
                anchor_ts,
                best_variant: *variant,
                best_path: path.clone(),
            });
        }
    }
    out
}

fn decrypt_and_cache(
    cache_dir: &Path,
    stem: &str,
    variant: char,
    dat_path: &Path,
    key: WechatV2Key,
) -> Option<PathBuf> {
    for ext in ["png", "jpg", "webp", "gif"] {
        let cached = cache_dir.join(format!("{stem}_{variant}.{ext}"));
        if cached.is_file() && cached.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            return Some(cached);
        }
    }
    let raw = read_file_capped(dat_path, MAX_MEDIA_BYTES, true).ok()?;
    let (data, ext) = decrypt_v2_dat_bytes(&raw, &key.aes_key, key.xor_key)?;
    if ext == "wxgf" {
        let out_jpg = cache_dir.join(format!("{stem}_{variant}.jpg"));
        if transcode_wxgf_to_jpg(&data, &out_jpg) {
            return Some(out_jpg);
        }
        return None;
    }
    let out_path = cache_dir.join(format!("{stem}_{variant}.{ext}"));
    write_secure_file(&out_path, &data).ok()?;
    Some(out_path)
}

/// 批量解析并只读解密指定会话中的图片消息，返回 `message_id -> 本地缓存图片绝对路径`。
pub fn resolve_session_decrypted_images(
    cache_root: &Path,
    session_id: &str,
    image_msgs: &[(String, i64)],
) -> HashMap<String, PathBuf> {
    let mut resolved = HashMap::new();
    if session_id.trim().is_empty() || image_msgs.is_empty() {
        return resolved;
    }
    let Some(docs) = wechat_documents_dir() else {
        return resolved;
    };
    let Some(key) = derive_local_wechat_v2_key() else {
        return resolved;
    };

    let chat_hash = md5_hex(session_id.as_bytes());
    let mut months = BTreeSet::new();
    for (_, ts) in image_msgs {
        for m in month_keys_for_ts(*ts) {
            months.insert(m);
        }
    }

    let candidates = collect_stem_candidates(&docs, &chat_hash, &months);
    if candidates.is_empty() {
        return resolved;
    }

    let mut ordered: Vec<(String, i64)> = image_msgs.to_vec();
    ordered.sort_by_key(|(_, ts)| *ts);

    let cache_dir = cache_root.join("media").join(&chat_hash);
    let mut claimed: HashSet<String> = HashSet::new();

    for (msg_id, ts) in ordered {
        let mut best_idx: Option<usize> = None;
        let mut best_score: (i64, u8, i64) = (i64::MAX, u8::MAX, i64::MAX);
        for (idx, cand) in candidates.iter().enumerate() {
            if claimed.contains(&cand.stem_key) {
                continue;
            }
            if cand.anchor_ts < ts - MATCH_BEFORE_SECS || cand.anchor_ts > ts + MATCH_AFTER_SECS {
                continue;
            }
            let diff = (cand.anchor_ts - ts).abs();
            let prio = match cand.best_variant {
                'h' => 0,
                'f' => 1,
                _ => 2,
            };
            let score = (diff, prio, cand.anchor_ts);
            if score < best_score {
                best_score = score;
                best_idx = Some(idx);
            }
        }
        if let Some(idx) = best_idx {
            let cand = &candidates[idx];
            if let Some(out_path) = decrypt_and_cache(
                &cache_dir,
                &cand.stem,
                cand.best_variant,
                &cand.best_path,
                key,
            ) {
                claimed.insert(cand.stem_key.clone());
                resolved.insert(msg_id, out_path);
            }
        }
    }

    resolved
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn sub_bytes(s: &mut [u8; 16]) {
        for b in s.iter_mut() {
            *b = SBOX[*b as usize];
        }
    }

    fn shift_rows(s: &mut [u8; 16]) {
        let t = s[1];
        s[1] = s[5];
        s[5] = s[9];
        s[9] = s[13];
        s[13] = t;

        s.swap(2, 10);
        s.swap(6, 14);

        let t3 = s[15];
        s[15] = s[11];
        s[11] = s[7];
        s[7] = s[3];
        s[3] = t3;
    }

    fn mix_columns(s: &mut [u8; 16]) {
        for col in 0..4 {
            let i = col * 4;
            let (a0, a1, a2, a3) = (s[i], s[i + 1], s[i + 2], s[i + 3]);
            s[i] = gf_mul(a0, 2) ^ gf_mul(a1, 3) ^ a2 ^ a3;
            s[i + 1] = a0 ^ gf_mul(a1, 2) ^ gf_mul(a2, 3) ^ a3;
            s[i + 2] = a0 ^ a1 ^ gf_mul(a2, 2) ^ gf_mul(a3, 3);
            s[i + 3] = gf_mul(a0, 3) ^ a1 ^ a2 ^ gf_mul(a3, 2);
        }
    }

    fn aes128_encrypt_block(block: &[u8; 16], key: &[u8; 16]) -> [u8; 16] {
        let rks = expand_key_128(key);
        let mut state = *block;
        add_round_key(&mut state, &rks[0]);
        for r in 1..=9 {
            sub_bytes(&mut state);
            shift_rows(&mut state);
            mix_columns(&mut state);
            add_round_key(&mut state, &rks[r]);
        }
        sub_bytes(&mut state);
        shift_rows(&mut state);
        add_round_key(&mut state, &rks[10]);
        state
    }

    pub(crate) fn build_v2_dat_fixture(plaintext: &[u8], aes_key: &[u8; 16], xor_key: u8) -> Vec<u8> {
        let aes_size = (plaintext.len() / 16).min(2) * 16;
        let xor_part = &plaintext[aes_size..];
        let mut raw = Vec::new();
        raw.extend_from_slice(V2_HEADER);
        raw.extend_from_slice(&(aes_size as u32).to_le_bytes());
        raw.extend_from_slice(&(xor_part.len() as u32).to_le_bytes());
        raw.push(0x01);
        for chunk in plaintext[..aes_size].chunks_exact(16) {
            let mut blk = [0u8; 16];
            blk.copy_from_slice(chunk);
            raw.extend_from_slice(&aes128_encrypt_block(&blk, aes_key));
        }
        // 模拟微信 V2 容器的 16 字节 PKCS#7 gap 块
        raw.extend_from_slice(&[0x5au8; 16]);
        for &b in xor_part {
            raw.push(b ^ xor_key);
        }
        raw
    }

    #[test]
    fn md5_matches_rfc1321_and_wechat_chat_hash() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"49216627779@chatroom"),
            "2cafce3a9bf16860ab9deafda13eeb45"
        );
    }

    #[test]
    fn aes128_matches_nist_fips197_appendix_b() {
        let key: [u8; 16] = [
            0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6,
            0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f, 0x3c,
        ];
        let pt: [u8; 16] = [
            0x32, 0x43, 0xf6, 0xa8, 0x88, 0x5a, 0x30, 0x8d,
            0x31, 0x31, 0x98, 0xa2, 0xe0, 0x37, 0x07, 0x34,
        ];
        let ct: [u8; 16] = [
            0x39, 0x25, 0x84, 0x1d, 0x02, 0xdc, 0x09, 0xfb,
            0xdc, 0x11, 0x85, 0x97, 0x19, 0x6a, 0x0b, 0x32,
        ];
        assert_eq!(aes128_encrypt_block(&pt, &key), ct);
        assert_eq!(aes128_decrypt_block(&ct, &key), pt);
    }

    #[test]
    fn decrypts_v2_dat_jpeg_and_png_with_gap16() {
        let key_hex = md5_hex(b"123456789demo_wxid");
        let mut aes_key = [0u8; 16];
        aes_key.copy_from_slice(&key_hex.as_bytes()[..16]);
        let xor_key = (123456789u64 & 0xff) as u8;

        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
        jpeg.extend_from_slice(&[0x42u8; 42]);
        jpeg.extend_from_slice(&[0xff, 0xd9]);

        let dat = build_v2_dat_fixture(&jpeg, &aes_key, xor_key);
        let (out, ext) = decrypt_v2_dat_bytes(&dat, &aes_key, xor_key).expect("decrypt jpg");
        assert_eq!(ext, "jpg");
        assert_eq!(out, jpeg);

        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        png.extend_from_slice(&[0x11u8; 32]);
        png.extend_from_slice(b"IEND\xae\x42\x60\x82");
        let dat_png = build_v2_dat_fixture(&png, &aes_key, xor_key);
        let (out_png, ext_png) =
            decrypt_v2_dat_bytes(&dat_png, &aes_key, xor_key).expect("decrypt png");
        assert_eq!(ext_png, "png");
        assert_eq!(out_png, png);
    }

    #[test]
    fn resolves_session_images_preferring_hd_over_thumb() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("weslack-media-unit-{unique}"));
        let docs = root.join("docs");
        let cache = root.join("cache");
        let kv = docs.join("app_data/net/kvcomm");
        let session_id = "999999@chatroom";
        let chat_hash = md5_hex(session_id.as_bytes());
        let now_ts = Utc::now().timestamp();
        let month = month_keys_for_ts(now_ts)[0].clone();
        let img_dir = docs
            .join("xwechat_files/demo_wxid_ab12/msg/attach")
            .join(&chat_hash)
            .join(&month)
            .join("Img");
        fs::create_dir_all(&kv).expect("kv");
        fs::create_dir_all(&img_dir).expect("img_dir");
        fs::write(kv.join("key_123456789_0.statistic"), b"ok").expect("kv file");

        let cfg = root.join("vault.json");
        fs::write(&cfg, r#"{"wxid":"demo_wxid_ab12"}"#).expect("cfg");

        let key_hex = md5_hex(b"123456789demo_wxid");
        let mut aes_key = [0u8; 16];
        aes_key.copy_from_slice(&key_hex.as_bytes()[..16]);
        let xor_key = (123456789u64 & 0xff) as u8;

        let mut thumb_jpg = vec![0xff, 0xd8, 0xff, 0xe0];
        thumb_jpg.extend_from_slice(&[0x11u8; 32]);
        thumb_jpg.extend_from_slice(&[0xff, 0xd9]);

        let mut hd_png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        hd_png.extend_from_slice(&[0x22u8; 48]);
        hd_png.extend_from_slice(b"IEND\xae\x42\x60\x82");

        let stem = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        fs::write(
            img_dir.join(format!("{stem}_t.dat")),
            build_v2_dat_fixture(&thumb_jpg, &aes_key, xor_key),
        )
        .expect("write thumb");
        fs::write(
            img_dir.join(format!("{stem}_h.dat")),
            build_v2_dat_fixture(&hd_png, &aes_key, xor_key),
        )
        .expect("write hd");

        std::env::set_var("WESLACK_WECHAT_DOCUMENTS_DIR", &docs);
        std::env::set_var("WESLACK_VAULT_CONFIG", &cfg);
        let map = resolve_session_decrypted_images(
            &cache,
            session_id,
            &[("m-img-1".to_string(), now_ts)],
        );
        std::env::remove_var("WESLACK_WECHAT_DOCUMENTS_DIR");
        std::env::remove_var("WESLACK_VAULT_CONFIG");

        let path = map.get("m-img-1").expect("resolved hd image");
        assert!(path.to_string_lossy().ends_with("_h.png"));
        assert_eq!(fs::read(path).expect("read decrypted"), hd_png);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn selects_largest_vps_segment_from_wxgf_container() {
        let mut payload = b"wxgf".to_vec();
        payload.extend_from_slice(&[0u8; 36]);
        let mut alpha_mask = vec![0, 0, 0, 1, 0x40];
        alpha_mask.extend_from_slice(&vec![0xaa; 195]);
        let mut rgb_frame = vec![0, 0, 0, 1, 0x40];
        rgb_frame.extend_from_slice(&vec![0xbb; 30_000]);
        payload.extend_from_slice(&alpha_mask);
        payload.extend_from_slice(&rgb_frame);

        assert_eq!(
            select_best_wxgf_hevc_stream(&payload),
            Some(rgb_frame.as_slice())
        );

        let mut single = b"wxgf".to_vec();
        single.extend_from_slice(&[0u8; 16]);
        let mut vps_only = vec![0, 0, 0, 1, 0x40];
        vps_only.extend_from_slice(&[0xcc; 256]);
        single.extend_from_slice(&vps_only);
        assert_eq!(
            select_best_wxgf_hevc_stream(&single),
            Some(vps_only.as_slice())
        );

        let mut non_vps = b"wxgf".to_vec();
        non_vps.extend_from_slice(&[0u8; 12]);
        let mut sps_stream = vec![0, 0, 0, 1, 0x42];
        sps_stream.extend_from_slice(&[0xdd; 128]);
        non_vps.extend_from_slice(&sps_stream);
        assert_eq!(
            select_best_wxgf_hevc_stream(&non_vps),
            Some(sps_stream.as_slice())
        );

        assert_eq!(select_best_wxgf_hevc_stream(b"wxgf\x01\x02\x03\x04"), None);
    }
}
