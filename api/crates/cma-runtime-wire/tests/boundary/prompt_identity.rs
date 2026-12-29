use cma_runtime_wire::prompt_identity::PromptIdentity;

const PREFIX: &str = "cma-prompt-v1-";
const MIXED: &str = "0123456789abcdefABCDEF01234567890123456789abcdefABCDEF0123456789";

#[test]
fn parse_keeps_exact_prompt_grammar() {
    for digest in [MIXED.to_owned(), "a".repeat(64), "F".repeat(64)] {
        let text = format!("{PREFIX}{digest}");
        let parsed = PromptIdentity::parse(&text).expect("exact prompt identity");
        assert_eq!(parsed.as_str().as_bytes(), text.as_bytes());
    }

    for text in [
        String::new(),
        "initialize".to_owned(),
        PREFIX.to_owned(),
        format!("{PREFIX}{}", &MIXED[..63]),
        format!("{PREFIX}{MIXED}0"),
        format!(" {PREFIX}{MIXED}"),
        format!("{PREFIX}{MIXED}\n"),
        format!("cma-prompt-v2-{MIXED}"),
        format!("cma-prompt-v1:{MIXED}"),
        format!("cma-prompt-v1{MIXED}"),
        format!("CMA-prompt-v1-{MIXED}"),
        format!("é{PREFIX}{MIXED}"),
        format!("{PREFIX}{}é", &MIXED[..62]),
        format!("{PREFIX}{}０", &MIXED[..61]),
        format!("{PREFIX}{}😀", &MIXED[..60]),
    ] {
        assert!(PromptIdentity::parse(&text).is_none(), "{text:?}");
    }

    for offset in 0..PREFIX.len() {
        let mut text = format!("{PREFIX}{MIXED}");
        text.replace_range(offset..offset + 1, "X");
        assert!(PromptIdentity::parse(&text).is_none(), "{text:?}");
    }

    let hex = b"0123456789abcdefABCDEF";
    for offset in [0, 32, 63] {
        for byte in 0..=127u8 {
            let mut digest = MIXED.to_owned();
            digest.replace_range(offset..offset + 1, &char::from(byte).to_string());
            let text = format!("{PREFIX}{digest}");
            let parsed = PromptIdentity::parse(&text);
            assert_eq!(
                parsed.as_ref().map(PromptIdentity::as_str),
                hex.contains(&byte).then_some(text.as_str()),
                "byte {byte:#04x} at digest offset {offset}",
            );
        }
    }
}

#[test]
fn as_str_keeps_owned_mixed_case_text() {
    let original = concat!(
        "cma-prompt-v1-",
        "0123456789abcdefABCDEF0123456789",
        "0123456789abcdefABCDEF0123456789",
    );
    let mut input = original.to_owned();
    let parsed = PromptIdentity::parse(&input).expect("mixed-case prompt identity");
    input.make_ascii_lowercase();
    assert_ne!(input.as_str(), original);
    assert_eq!(parsed.as_str(), original);
    drop(input);
    assert_eq!(parsed.as_str().as_bytes(), original.as_bytes());
}
