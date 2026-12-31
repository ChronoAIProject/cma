use cma_runtime_wire::prompt_identity::PromptIdentity;

#[test]
fn process_identity_handles_decimal_edges() {
    use cma_runtime_wire::agent_process_identity::AgentProcessAction::{Close, Open};
    for (action, prefix) in [(Open, "agent:slot:open:"), (Close, "agent:slot:close:")] {
        assert_eq!(action.prefix("slot"), prefix);
        assert_eq!(action.operation_id("slot", 1), format!("{prefix}v1"));
        for number in [0, 1, 2, 10, 1234567890, u64::MAX] {
            let identity = if number == 1 {
                format!("{prefix}v1")
            } else {
                format!("{prefix}{number}:v1")
            };
            assert_eq!(action.operation_id("slot", number), identity);
            assert_eq!(
                action.incarnation("slot", &identity),
                (number != 0).then_some(number)
            );
        }
        for suffix in [
            "01:v1",
            "1:v1",
            "0:v1",
            "+2:v1",
            "２:v1",
            "18446744073709551616:v1",
            "",
        ] {
            assert_eq!(
                action.incarnation("slot", &format!("{prefix}{suffix}")),
                None
            );
        }
        assert_eq!(action.incarnation("wrong", &format!("{prefix}v1")), None);
        let prefix_bytes = action.prefix("").len();
        let maximum = "a".repeat(256 - prefix_bytes - 2);
        assert_eq!(
            action.incarnation(&maximum, &action.operation_id(&maximum, 1)),
            Some(1)
        );
        let oversized = format!("{maximum}a");
        assert_eq!(
            action.incarnation(&oversized, &action.operation_id(&oversized, 1)),
            None
        );
    }
}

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
#[test]
fn retained_request_identity_digests_match_literal_fixtures() {
    use cma_runtime_wire::agent_sandbox::pool::home_origin::v2_claim_name;
    use cma_runtime_wire::hosted::acp_inbound::permission_id;
    use cma_runtime_wire::PermissionLocator;

    assert_eq!(
        PromptIdentity::new("conversation", 4, 9).as_str(),
        "cma-prompt-v1-4c5646e5067aa7e634fd701accae467f13d40c1a25ac52b30c2d011ff2006867",
    );
    assert_eq!(
        v2_claim_name("fixture-deployment", "fixture-sandbox", 3),
        "cma-claim-88d7ca341e8605ba10cd4b1e465b62f315fb18bad5d3e862",
    );
    assert_eq!(
        permission_id(&PermissionLocator::new("fixture-locator")),
        "9dd99716509570b6ace5d95c257c223fca2186ff5f4bd2c48f00414764c2e4a9",
    );
}

#[test]
fn public_decimal_exports_preserve_canonical_successor_rules() {
    use cma_runtime_wire::agent_process_identity::{parse_decimal, unsigned_decimal_text};

    for (value, text) in [(0, "0"), (1, "1"), (2, "2"), (u64::MAX, "18446744073709551615")] {
        assert_eq!(unsigned_decimal_text(value), text);
        assert_eq!(parse_decimal(text.as_bytes()), (value > 1).then_some(value));
    }
    for bad in [b"".as_slice(), b"02", b"+2", b"2 ", b"18446744073709551616", "２".as_bytes()] {
        assert_eq!(parse_decimal(bad), None);
    }
}
