use super::*;

#[test]
fn allows_clean_chinese_english_mixed_prose_emoji_code_and_whitespace() {
    let valid_samples = [
        "",
        "Hello, world!",
        "你好，今天下午 3 点同步项目进度。",
        "STM32F407ZET6 供电 3.3V，贴 100nF 与 4.7kΩ（0402 封装），地址 0x1F00，版本 v4.0.0。",
        "发布成功 🎉🚀✅ 支持 👨‍👩‍👧‍👦 组合 Emoji 和 ❤️‍🔥！",
        "第一行内容\n第二行\t缩进内容\r\n第三行完成。",
        "fn main() {\n\tprintln!(\"Hello, 世界! 100% OK\");\n}\n",
        "SELECT id, name FROM orders WHERE status = '已审核' AND total >= 100.50;",
        "café, naïve, résumé, über, São Paulo, Ångström, é你",
        "价格 €199 或 199€，误差 ±0.5%，温度 -40℃~85℃。",
        "日本語のテスト：カタカナとひらがな、漢字の混在。",
        "한국어 테스트 메시지입니다.",
        "Markdown **bold**, `inline_code`, https://example.com/docs?lang=zh&page=2",
        "Wait??? Really?! Yes!!!",
    ];

    for sample in valid_samples {
        let verdict = inspect_text(sample);
        assert!(
            !verdict.blocked && verdict.clean,
            "valid sample falsely flagged: sample={sample:?}, verdict={verdict:?}"
        );
        assert!(guard_delivery_text(sample, "text").is_ok());
    }
}

#[test]
fn blocks_nul_and_illegal_control_characters_while_allowing_tab_cr_lf() {
    for bad in [
        "hello\0world",
        "prefix\x01suffix",
        "bell\x07alert",
        "escape\x1b[31mred",
        "del\x7fchar",
        "c1\u{0085}control",
        "c1\u{009B}csi",
    ] {
        let verdict = inspect_text(bad);
        assert!(
            verdict.blocked,
            "control char payload must be blocked: {bad:?}"
        );
        assert!(
            verdict
                .findings
                .iter()
                .any(|f| f.kind == MojibakeFindingKind::ControlChar)
        );
        let err = guard_delivery_text(bad, "text").unwrap_err();
        assert_eq!(err.code(), "INVALID_ARGS");
    }

    // Tabs and newlines remain clean.
    assert!(inspect_text("col1\tcol2\r\nrow2\n").clean);
}

#[test]
fn blocks_unicode_replacement_character_and_respects_config_budget() {
    let single = "发送内容包含损坏字符\u{FFFD}";
    let verdict = inspect_text(single);
    assert!(verdict.blocked);
    assert!(
        verdict
            .findings
            .iter()
            .any(|f| f.kind == MojibakeFindingKind::ReplacementChar)
    );

    let burst = "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}";
    assert!(inspect_text(burst).blocked);

    // Custom config tolerating up to 1 replacement char allows `single` but blocks `burst`.
    let tolerant = MojibakeGuardConfig {
        max_replacement_chars: 1,
        ..Default::default()
    };
    assert!(!inspect_text_with_config(single, &tolerant).blocked);
    assert!(inspect_text_with_config(burst, &tolerant).blocked);
}

#[test]
fn blocks_utf8_decoded_as_latin1_and_cp1252_mojibake() {
    let latin1_mojibake = [
        // 2-byte UTF-8 accented chars decoded as Latin-1 (`é`, `ü`, `ö`, `©`, `°`)
        "cafÃ© rÃ©sumÃ© Ã¼ber",
        "Â© 2027 Â°C",
        // 3-byte UTF-8 CJK decoded as Latin-1 / CP1252 ("中文", "你好", "测试")
        "ä¸\u{AD}æ–‡",
        "ä½\u{A0}å¥½",
        "æµ‹è¯•æ¶ˆæ\u{81}¯",
        // 3-byte UTF-8 smart quotes & em-dash decoded as CP1252
        "â€œhelloâ€\u{9D} â€” test",
        // 4-byte UTF-8 emoji (😀) decoded as CP1252
        "Status: ðŸ˜€",
    ];

    for bad in latin1_mojibake {
        let verdict = inspect_text(bad);
        assert!(
            verdict.blocked,
            "Latin-1/CP1252 mojibake must be blocked: {bad:?}, verdict={verdict:?}"
        );
        assert!(
            verdict
                .findings
                .iter()
                .any(|f| f.kind == MojibakeFindingKind::Utf8AsLatin1Cluster),
            "expected Utf8AsLatin1Cluster for {bad:?}, got {:?}",
            verdict.findings
        );
    }
}

#[test]
fn blocks_utf8_decoded_as_gbk_mojibake_and_memory_fill_signatures() {
    let gbk_mojibake = [
        "锟斤拷",
        "日志内容出现锟斤拷请核查",
        "浣犲ソ",             // "你好" UTF-8 decoded as GBK
        "涓\u{E15F}枃",       // "中文" UTF-8 decoded as GBK (with PUA)
        "娴嬭瘯",             // "测试" UTF-8 decoded as GBK
        "鍙戦€",              // "发送" UTF-8 decoded as GBK (with glued €)
        "绯荤粺閿欒\u{E1E4}", // "系统错误" UTF-8 decoded as GBK
        "浣犲ソ涓栫晫",       // "你好世界" UTF-8 decoded as GBK
    ];

    for bad in gbk_mojibake {
        let verdict = inspect_text(bad);
        assert!(
            verdict.blocked,
            "UTF-8-as-GBK mojibake must be blocked: {bad:?}, verdict={verdict:?}"
        );
        assert!(
            verdict
                .findings
                .iter()
                .any(|f| f.kind == MojibakeFindingKind::Utf8AsGbkCluster),
            "expected Utf8AsGbkCluster for {bad:?}, got {:?}",
            verdict.findings
        );
    }

    for fill in ["烫烫烫烫烫烫", "屯屯屯屯屯屯"] {
        let verdict = inspect_text(fill);
        assert!(verdict.blocked);
        assert!(
            verdict
                .findings
                .iter()
                .any(|f| f.kind == MojibakeFindingKind::MemoryFillPattern)
        );
    }
}

#[test]
fn guard_error_never_leaks_raw_payload_and_preserves_not_delivered_disposition() {
    let secret_payload = "TOP_SECRET_TOKEN_9981 娴嬭瘯 锟斤拷";
    let err = guard_delivery_text(secret_payload, "text").unwrap_err();
    assert_eq!(err.code(), "INVALID_ARGS");
    let rendered = err.to_string();
    assert!(
        !rendered.contains("TOP_SECRET_TOKEN_9981"),
        "error message leaked raw payload: {rendered}"
    );
    match err {
        AppError::Adapter(adapter_err) => {
            assert_eq!(adapter_err.disposition, DeliverySemantics::not_delivered());
            let details_str = adapter_err
                .details
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default();
            assert!(!details_str.contains("TOP_SECRET_TOKEN_9981"));
            assert!(details_str.contains("mojibake_guard_blocked"));
        }
        other => panic!("expected AdapterError, got {other:?}"),
    }
}
