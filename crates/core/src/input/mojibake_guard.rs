//! Pre-delivery Mojibake (UTF-8 ↔ GBK/Latin-1 corruption) and illegal control
//! character circuit-breaker guard.
//!
//! Pure Rust, zero external dependencies, deterministic and offline-testable.
//! Protects desktop text delivery (`type`, `set-value`, `clipboard-set`, and
//! `batch` preparation) from injecting garbled Chinese/Unicode payloads or
//! illegal control characters into target applications while preserving valid
//! CJK–English mixed prose, Emoji, European accented Latin, source code, tabs,
//! and line breaks (`\t`, `\n`, `\r`).

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{AdapterError, AppError, DeliverySemantics, ErrorCode};

/// Configuration thresholds for [`inspect_text_with_config`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MojibakeGuardConfig {
    /// Maximum tolerated Unicode Replacement Characters (`\u{FFFD}`) before
    /// blocking delivery. Defaults to `0` (any replacement char blocks).
    pub max_replacement_chars: usize,
    /// Block NUL (`\0`), illegal C0 (`0x01..=0x1F` excluding `\t`/`\n`/`\r`),
    /// DEL (`0x7F`), and C1 (`0x80..=0x9F`) control characters. Defaults to `true`.
    pub block_control_chars: bool,
    /// Minimum aggregate corruption score in `[0.0, 1.0]` required to trip the
    /// circuit-breaker. Defaults to `0.60`.
    pub block_score_threshold: f64,
}

impl Default for MojibakeGuardConfig {
    fn default() -> Self {
        Self {
            max_replacement_chars: 0,
            block_control_chars: true,
            block_score_threshold: 0.60,
        }
    }
}

/// Specific corruption pattern detected by the mojibake guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MojibakeFindingKind {
    ControlChar,
    ReplacementChar,
    Utf8AsLatin1Cluster,
    Utf8AsGbkCluster,
    MemoryFillPattern,
}

/// Privacy-safe diagnostic finding (never embeds raw user payload text).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MojibakeFinding {
    pub kind: MojibakeFindingKind,
    pub byte_offset: usize,
    pub match_len: usize,
    pub severity: f64,
    pub reason: String,
}

/// Structured evaluation verdict returned by [`inspect_text`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MojibakeVerdict {
    pub clean: bool,
    pub blocked: bool,
    pub score: f64,
    pub findings: Vec<MojibakeFinding>,
    pub summary: String,
}

/// Inspects `text` with [`MojibakeGuardConfig::default`].
pub fn inspect_text(text: &str) -> MojibakeVerdict {
    inspect_text_with_config(text, &MojibakeGuardConfig::default())
}

/// Inspects `text` with custom [`MojibakeGuardConfig`].
pub fn inspect_text_with_config(text: &str, config: &MojibakeGuardConfig) -> MojibakeVerdict {
    if text.is_empty() {
        return MojibakeVerdict {
            clean: true,
            blocked: false,
            score: 0.0,
            findings: Vec::new(),
            summary: "clean".to_string(),
        };
    }

    let mut findings = Vec::new();
    let mut hard_block = false;

    if config.block_control_chars {
        detect_control_chars(text, &mut findings, &mut hard_block);
    }
    detect_replacement_chars(
        text,
        config.max_replacement_chars,
        &mut findings,
        &mut hard_block,
    );
    detect_utf8_as_latin1_or_cp1252(text, &mut findings);
    detect_utf8_as_gbk_and_memory_fill(text, &mut findings, &mut hard_block);

    let raw_score: f64 = findings.iter().map(|f| f.severity).sum();
    let score = ((raw_score.clamp(0.0, 1.0)) * 10_000.0).round() / 10_000.0;
    let blocked = hard_block || score >= config.block_score_threshold;
    let clean = findings.is_empty();
    let summary = if clean {
        "clean".to_string()
    } else if blocked {
        format!(
            "blocked: {} corruption signal(s) detected (score={:.2})",
            findings.len(),
            score
        )
    } else {
        format!(
            "warning: {} low-severity signal(s) observed (score={:.2})",
            findings.len(),
            score
        )
    };

    MojibakeVerdict {
        clean,
        blocked,
        score,
        findings,
        summary,
    }
}

/// Pre-delivery circuit-breaker helper invoked before injecting text via
/// `type`, `set-value`, `clipboard-set`, or `batch` preparation.
///
/// Never leaks raw user payload text inside the returned error or details JSON.
pub fn guard_delivery_text(text: &str, field_name: &str) -> Result<(), AppError> {
    guard_delivery_text_with_config(text, field_name, &MojibakeGuardConfig::default())
}

/// Configurable variant of [`guard_delivery_text`].
pub fn guard_delivery_text_with_config(
    text: &str,
    field_name: &str,
    config: &MojibakeGuardConfig,
) -> Result<(), AppError> {
    let verdict = inspect_text_with_config(text, config);
    if !verdict.blocked {
        return Ok(());
    }

    let kinds: Vec<&'static str> = verdict
        .findings
        .iter()
        .map(|f| match f.kind {
            MojibakeFindingKind::ControlChar => "control_char",
            MojibakeFindingKind::ReplacementChar => "replacement_char",
            MojibakeFindingKind::Utf8AsLatin1Cluster => "utf8_as_latin1_cluster",
            MojibakeFindingKind::Utf8AsGbkCluster => "utf8_as_gbk_cluster",
            MojibakeFindingKind::MemoryFillPattern => "memory_fill_pattern",
        })
        .collect();

    Err(AdapterError::new(
        ErrorCode::InvalidArgs,
        format!(
            "Delivery blocked by mojibake_guard on '{field_name}': {}",
            verdict.summary
        ),
    )
    .with_suggestion(
        "Verify UTF-8 encoding (avoid GBK/Latin-1 double-decoding or raw control bytes) and pipe text via UTF-8 --stdin",
    )
    .with_details(json!({
        "kind": "mojibake_guard_blocked",
        "field": field_name,
        "score": verdict.score,
        "finding_count": verdict.findings.len(),
        "finding_kinds": kinds,
        "findings": verdict.findings,
    }))
    .with_disposition(DeliverySemantics::not_delivered())
    .into())
}

fn is_illegal_control(c: char) -> bool {
    matches!(
        c as u32,
        0x0000 | 0x0001..=0x0008 | 0x000B | 0x000C | 0x000E..=0x001F | 0x007F | 0x0080..=0x009F
    )
}

fn detect_control_chars(text: &str, findings: &mut Vec<MojibakeFinding>, hard_block: &mut bool) {
    let mut first_offset: Option<usize> = None;
    let mut count = 0usize;
    let mut has_nul = false;

    for (offset, ch) in text.char_indices() {
        if is_illegal_control(ch) {
            if first_offset.is_none() {
                first_offset = Some(offset);
            }
            if ch == '\0' {
                has_nul = true;
            }
            count += 1;
        }
    }

    if let Some(offset) = first_offset {
        *hard_block = true;
        let reason = if has_nul {
            format!("contains NUL/illegal control character(s) (count={count})")
        } else {
            format!("contains illegal C0/C1/DEL control character(s) (count={count})")
        };
        findings.push(MojibakeFinding {
            kind: MojibakeFindingKind::ControlChar,
            byte_offset: offset,
            match_len: count,
            severity: 1.0,
            reason,
        });
    }
}

fn detect_replacement_chars(
    text: &str,
    max_allowed: usize,
    findings: &mut Vec<MojibakeFinding>,
    hard_block: &mut bool,
) {
    let mut first_offset: Option<usize> = None;
    let mut count = 0usize;
    for (offset, ch) in text.char_indices() {
        if ch == '\u{FFFD}' {
            if first_offset.is_none() {
                first_offset = Some(offset);
            }
            count += 1;
        }
    }
    if count > max_allowed {
        *hard_block = true;
        findings.push(MojibakeFinding {
            kind: MojibakeFindingKind::ReplacementChar,
            byte_offset: first_offset.unwrap_or(0),
            match_len: count,
            severity: if count >= 2 { 1.0 } else { 0.85 },
            reason: format!(
                "contains {count} Unicode replacement character(s) (U+FFFD), indicating lossy decoding"
            ),
        });
    }
}

/// Maps a Unicode scalar value back to its single byte in ISO-8859-1 or
/// Windows-1252 (`0x80..=0xFF`), returning `None` for ASCII or non-Latin-1 chars.
fn reverse_latin1_or_cp1252_byte(c: char) -> Option<u8> {
    let code = c as u32;
    if (0x80..=0xFF).contains(&code) {
        return u8::try_from(code).ok();
    }
    // Windows-1252 0x80..=0x9F Unicode mappings.
    match c {
        '\u{20AC}' => Some(0x80), // €
        '\u{201A}' => Some(0x82), // ‚
        '\u{0192}' => Some(0x83), // ƒ
        '\u{201E}' => Some(0x84), // „
        '\u{2026}' => Some(0x85), // …
        '\u{2020}' => Some(0x86), // †
        '\u{2021}' => Some(0x87), // ‡
        '\u{02C6}' => Some(0x88), // ˆ
        '\u{2030}' => Some(0x89), // ‰
        '\u{0160}' => Some(0x8A), // Š
        '\u{2039}' => Some(0x8B), // ‹
        '\u{0152}' => Some(0x8C), // Œ
        '\u{017D}' => Some(0x8E), // Ž
        '\u{2018}' => Some(0x91), // ‘
        '\u{2019}' => Some(0x92), // ’
        '\u{201C}' => Some(0x93), // “
        '\u{201D}' => Some(0x94), // ”
        '\u{2022}' => Some(0x95), // •
        '\u{2013}' => Some(0x96), // –
        '\u{2014}' => Some(0x97), // —
        '\u{02DC}' => Some(0x98), // ˜
        '\u{2122}' => Some(0x99), // ™
        '\u{0161}' => Some(0x9A), // š
        '\u{203A}' => Some(0x9B), // ›
        '\u{0153}' => Some(0x9C), // œ
        '\u{017E}' => Some(0x9E), // ž
        '\u{0178}' => Some(0x9F), // Ÿ
        _ => None,
    }
}

fn is_utf8_cont_byte(b: u8) -> bool {
    (0x80..=0xBF).contains(&b)
}

/// Detects UTF-8 multi-byte sequences misdecoded as ISO-8859-1 / Windows-1252
/// by mathematically verifying inverse single-byte re-assembly back into valid
/// non-ASCII UTF-8 code points (such as `Ã©`, `Â°`, `ä¸­æ–‡`, `ä½ å¥½`, `æµ‹è¯•`,
/// `â€”`, `ðŸ˜€`).
fn detect_utf8_as_latin1_or_cp1252(text: &str, findings: &mut Vec<MojibakeFinding>) {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0usize;
    let mut first_offset: Option<usize> = None;
    let mut two_byte_hits = 0usize;
    let mut multibyte_hits = 0usize;
    let mut cjk_decoded_hits = 0usize;

    while i < chars.len() {
        let (offset, ch) = chars[i];
        let Some(b0) = reverse_latin1_or_cp1252_byte(ch) else {
            i += 1;
            continue;
        };

        // 4-byte UTF-8 sequence (e.g. Emoji decoded as CP1252: "ðŸ˜€").
        if (0xF0..=0xF4).contains(&b0) && i + 3 < chars.len() {
            if let (Some(b1), Some(b2), Some(b3)) = (
                reverse_latin1_or_cp1252_byte(chars[i + 1].1),
                reverse_latin1_or_cp1252_byte(chars[i + 2].1),
                reverse_latin1_or_cp1252_byte(chars[i + 3].1),
            ) {
                if is_utf8_cont_byte(b1) && is_utf8_cont_byte(b2) && is_utf8_cont_byte(b3) {
                    let buf = [b0, b1, b2, b3];
                    if std::str::from_utf8(&buf).is_ok() {
                        if first_offset.is_none() {
                            first_offset = Some(offset);
                        }
                        multibyte_hits += 1;
                        i += 4;
                        continue;
                    }
                }
            }
        }

        // 3-byte UTF-8 sequence (CJK / CJK punct / smart quotes decoded as Latin-1/CP1252).
        if (0xE0..=0xEF).contains(&b0) && i + 2 < chars.len() {
            if let (Some(b1), Some(b2)) = (
                reverse_latin1_or_cp1252_byte(chars[i + 1].1),
                reverse_latin1_or_cp1252_byte(chars[i + 2].1),
            ) {
                if is_utf8_cont_byte(b1) && is_utf8_cont_byte(b2) {
                    let buf = [b0, b1, b2];
                    if let Ok(decoded) = std::str::from_utf8(&buf) {
                        if let Some(dc) = decoded.chars().next() {
                            if first_offset.is_none() {
                                first_offset = Some(offset);
                            }
                            multibyte_hits += 1;
                            if is_han(dc) || is_cjk_punct(dc) {
                                cjk_decoded_hits += 1;
                            }
                            i += 3;
                            continue;
                        }
                    }
                }
            }
        }

        // 2-byte UTF-8 sequence (`Ã` = 0xC3 or `Â` = 0xC2 + continuation byte).
        if matches!(b0, 0xC2 | 0xC3) && i + 1 < chars.len() {
            if let Some(b1) = reverse_latin1_or_cp1252_byte(chars[i + 1].1) {
                if is_utf8_cont_byte(b1) {
                    let buf = [b0, b1];
                    if std::str::from_utf8(&buf).is_ok() {
                        if first_offset.is_none() {
                            first_offset = Some(offset);
                        }
                        two_byte_hits += 1;
                        i += 2;
                        continue;
                    }
                }
            }
        }

        i += 1;
    }

    let total_hits = two_byte_hits + multibyte_hits;
    if total_hits == 0 {
        return;
    }

    let severity = if cjk_decoded_hits >= 1 || multibyte_hits >= 2 || two_byte_hits >= 2 {
        0.95
    } else if multibyte_hits == 1 {
        0.75
    } else {
        // Single `Ã` + Latin-1 continuation pair (e.g. `Ã©`) is still very strong.
        0.65
    };

    findings.push(MojibakeFinding {
        kind: MojibakeFindingKind::Utf8AsLatin1Cluster,
        byte_offset: first_offset.unwrap_or(0),
        match_len: total_hits,
        severity,
        reason: format!(
            "detected {total_hits} UTF-8 sequence(s) misdecoded as Latin-1/Windows-1252 (2-byte={two_byte_hits}, 3/4-byte={multibyte_hits})"
        ),
    });
}

fn is_han(c: char) -> bool {
    matches!(
        c,
        '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{3134F}'
    )
}

fn is_cjk_punct(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FFEF}')
}

fn is_pua(c: char) -> bool {
    matches!(c, '\u{E000}'..='\u{F8FF}')
}

fn is_hiragana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{309F}')
}

fn is_katakana(c: char) -> bool {
    matches!(c, '\u{30A0}'..='\u{30FF}')
}

/// Rare GBK/3 & GBK/4 characters systematically generated when UTF-8 Chinese
/// (`E4..E9, 80..BF, 80..BF`) is decoded as GBK/CP936. Excluded from everyday
/// simplified Chinese prose to maintain near-zero false positives.
const GBK_MOJIBAKE_SIGNATURE_CHARS: &[char] = &[
    '娴', '嬭', '瘯', '浣', '犲', '涓', '鍙', '戦', '閺', '鏄', '璇', '鎴', '鍥', '鍛', '鐣', '鍩',
    '鍐', '鍒', '鍗', '鍘', '鍚', '鍜', '鍝', '鍦', '庝', '绯', '荤', '粺', '閿', '欒', '纭', '鎻',
    '愪', '鏌', '厤', '缃', '锛', '銆', '鈥', '枃', '栫', '晫', '鍓', '闂', '棰', '缁', '敱', '夎',
    '濂', '鑰', '綆', '瓧', '楗', '幆', '梾', '鑺', '敓', '彂', '偍', '搷', '綔', '挃', '嚜', '犺',
    '愮', '悊', '垬', '湇', '鍔', '櫒', '唴', '湴', '潃', '榪', '彇', '懆', '偓', '厛', '紑', '濮',
    '晥', '枌', '敹', '彚', '曟', '叧', '棴', '嚳', '湵', '戙', '徟', '悓', '偛', '矆', '徎', '挌',
    '叆', '棞', '樈', '暠', '噣', '浀', '锘', '鐟', '閳', '閻', '鍕', '鍡', '鍤', '鍨', '鍫', '鍭',
    '鍲', '鍴', '鍷', '鍹', '鍻', '鍽', '鍿', '鎁', '鎃', '鎅', '鎇', '鎉', '鎋', '鎍', '鎐', '鎒',
    '鎕', '鎗', '鎙', '鎜', '鎞', '鎠', '鎤', '鎦', '鎨', '鎪', '鎬', '鎮', '鎲', '鎴', '鎾', '鏀',
    '鏆', '鏉', '鏐', '鏒', '鏔', '鏕', '鏙', '鏜', '鏠', '鏣', '鏦', '鏩', '鏬', '鏯', '鏲', '鏵',
    '鏸', '鏺', '鏼', '鏾', '鐁', '鐄', '鐇', '鐉', '鐋', '鐎', '鐐', '鐓', '鐖', '鐚', '鐝', '鐠',
    '鐣', '鐦', '鐬', '鐯', '鐱', '鐡', '鐷', '鐪', '鐽', '鑀', '鑂', '鑅', '鑈', '鑋', '鑎', '鑐',
    '鑑', '鑕', '鑘', '鑜', '鑟', '鑡', '鑤', '鑧', '鑪', '鑭', '鑯', '鑳', '鑵', '鑸', '鑻', '鑹',
    '钀', '闁', '閶', '閷', '閸', '閹', '閺', '閻', '閼', '閽', '閾', '閿', '闀', '闁', '闂', '闃',
    '闄', '闅', '闆', '闇', '闉', '闊', '闋', '闌', '闍', '闎', '闏', '闐', '闑', '闒', '闓', '闔',
];

fn is_gbk_signature_char(c: char) -> bool {
    GBK_MOJIBAKE_SIGNATURE_CHARS.contains(&c)
}

fn detect_utf8_as_gbk_and_memory_fill(
    text: &str,
    findings: &mut Vec<MojibakeFinding>,
    hard_block: &mut bool,
) {
    // 1. Classic exact Chinese mojibake / MSVC memory-fill signatures.
    if let Some(pos) = text.find("锟斤拷") {
        *hard_block = true;
        findings.push(MojibakeFinding {
            kind: MojibakeFindingKind::Utf8AsGbkCluster,
            byte_offset: pos,
            match_len: "锟斤拷".len(),
            severity: 1.0,
            reason: "detected classic UTF-8 U+FFFD-as-GBK mojibake signature ('锟斤拷')"
                .to_string(),
        });
    }
    for (pat, label) in [
        ("烫烫烫", "0xCC uninitialized stack fill ('烫烫烫')"),
        ("屯屯屯", "0xCD uninitialized heap fill ('屯屯屯')"),
    ] {
        if let Some(pos) = text.find(pat) {
            *hard_block = true;
            findings.push(MojibakeFinding {
                kind: MojibakeFindingKind::MemoryFillPattern,
                byte_offset: pos,
                match_len: pat.len(),
                severity: 0.95,
                reason: format!("detected {label}"),
            });
        }
    }

    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let has_hiragana = chars.iter().any(|(_, c)| is_hiragana(*c));

    // 2. Private Use Area (U+E000..=U+F8FF) mixed with Han (e.g. `涓枃`, `绯荤粺閿欒`).
    let mut pua_adjacent_han = 0usize;
    let mut first_pua_offset: Option<usize> = None;

    // 3. Stray `€` (GBK 0x80) glued directly to Han characters (`鍙戦€`),
    //    NOT currency expressions like `€100` or `100€`.
    let mut glued_euro_hits = 0usize;
    let mut first_euro_offset: Option<usize> = None;

    // 4. Isolated single Katakana character glued directly to GBK-signature/Han
    //    text in a non-Japanese string (e.g. `浣犲ソ` = "你好", `鏌ラ厤` = "查配").
    let mut isolated_katakana_hits = 0usize;
    let mut first_kana_offset: Option<usize> = None;

    // 5. Dense clusters of rare GBK/3-4 mojibake signature characters (`娴嬭瘯`,
    //    `浣犲ソ`, `绯荤粺閿欒`, `纭鎻愪氦`).
    let mut sig_count = 0usize;
    let mut max_sig_run = 0usize;
    let mut cur_sig_run = 0usize;
    let mut first_sig_offset: Option<usize> = None;

    for idx in 0..chars.len() {
        let (offset, ch) = chars[idx];
        let prev_char = idx.checked_sub(1).map(|p| chars[p].1);
        let next_char = chars.get(idx + 1).map(|n| n.1);

        if is_pua(ch)
            && (prev_char.is_some_and(|c| is_han(c) || is_pua(c))
                || next_char.is_some_and(|c| is_han(c) || is_pua(c)))
        {
            if first_pua_offset.is_none() {
                first_pua_offset = Some(offset);
            }
            pua_adjacent_han += 1;
        }

        if ch == '\u{20AC}' {
            let prev_is_han = prev_char.is_some_and(is_han);
            let next_is_han = next_char.is_some_and(is_han);
            let next_is_digit = next_char.is_some_and(|c| c.is_ascii_digit());
            let prev_is_digit = prev_char.is_some_and(|c| c.is_ascii_digit());
            if (prev_is_han || next_is_han) && !next_is_digit && !prev_is_digit {
                if first_euro_offset.is_none() {
                    first_euro_offset = Some(offset);
                }
                glued_euro_hits += 1;
            }
        }

        if !has_hiragana && is_katakana(ch) {
            let prev_is_kana = prev_char.is_some_and(is_katakana);
            let next_is_kana = next_char.is_some_and(is_katakana);
            let adjacent_sig = prev_char.is_some_and(is_gbk_signature_char)
                || next_char.is_some_and(is_gbk_signature_char);
            if !prev_is_kana && !next_is_kana && adjacent_sig {
                if first_kana_offset.is_none() {
                    first_kana_offset = Some(offset);
                }
                isolated_katakana_hits += 1;
            }
        }

        if is_gbk_signature_char(ch) {
            if first_sig_offset.is_none() {
                first_sig_offset = Some(offset);
            }
            sig_count += 1;
            cur_sig_run += 1;
            if cur_sig_run > max_sig_run {
                max_sig_run = cur_sig_run;
            }
        } else {
            cur_sig_run = 0;
        }
    }

    let gbk_evidence_score = compute_gbk_evidence_score(
        pua_adjacent_han,
        glued_euro_hits,
        isolated_katakana_hits,
        sig_count,
        max_sig_run,
    );

    if gbk_evidence_score > 0.0 {
        let offset = first_pua_offset
            .or(first_sig_offset)
            .or(first_euro_offset)
            .or(first_kana_offset)
            .unwrap_or(0);
        let evidence_count =
            pua_adjacent_han + glued_euro_hits + isolated_katakana_hits + sig_count;
        findings.push(MojibakeFinding {
            kind: MojibakeFindingKind::Utf8AsGbkCluster,
            byte_offset: offset,
            match_len: evidence_count,
            severity: gbk_evidence_score,
            reason: format!(
                "detected UTF-8-as-GBK mojibake cluster (sig_chars={sig_count}, max_run={max_sig_run}, pua={pua_adjacent_han}, glued_euro={glued_euro_hits}, isolated_kana={isolated_katakana_hits})"
            ),
        });
    }
}

fn compute_gbk_evidence_score(
    pua_adjacent_han: usize,
    glued_euro_hits: usize,
    isolated_katakana_hits: usize,
    sig_count: usize,
    max_sig_run: usize,
) -> f64 {
    if pua_adjacent_han >= 1 && (sig_count >= 1 || pua_adjacent_han >= 2) {
        return 0.95;
    }
    if pua_adjacent_han >= 1 {
        return 0.80;
    }
    if glued_euro_hits >= 1 && sig_count >= 1 {
        return 0.90;
    }
    if isolated_katakana_hits >= 1 && sig_count >= 1 {
        return 0.85;
    }
    if max_sig_run >= 3 || sig_count >= 4 {
        return 0.90;
    }
    if max_sig_run == 2 && sig_count >= 2 {
        return 0.70;
    }
    if glued_euro_hits >= 2 {
        return 0.70;
    }
    0.0
}

#[cfg(test)]
#[path = "mojibake_guard_tests.rs"]
mod tests;
