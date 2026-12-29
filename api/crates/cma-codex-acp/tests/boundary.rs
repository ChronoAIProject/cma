use std::collections::HashSet;

use cma_codex_acp::{is_valid_open_completion_challenge, RpcId};

#[test]
fn rpc_ids_keep_wire_type_and_text() {
    for (wire, expected, text, debug) in [
        (
            "-9223372036854775808",
            RpcId::Int(i64::MIN),
            None,
            "Int(-9223372036854775808)",
        ),
        ("0", RpcId::Int(0), None, "Int(0)"),
        (
            "9223372036854775807",
            RpcId::Int(i64::MAX),
            None,
            "Int(9223372036854775807)",
        ),
        (r#""0""#, RpcId::Str("0".into()), Some("0"), r#"Str("0")"#),
        (r#""""#, RpcId::Str(String::new()), Some(""), r#"Str("")"#),
        (
            r#""  MiXé  ""#,
            RpcId::Str("  MiXé  ".into()),
            Some("  MiXé  "),
            r#"Str("  MiXé  ")"#,
        ),
        (
            r#""  mixé  ""#,
            RpcId::Str("  mixé  ".into()),
            Some("  mixé  "),
            r#"Str("  mixé  ")"#,
        ),
    ] {
        let id: RpcId = serde_json::from_str(wire).unwrap();
        assert_eq!(id, expected);
        assert_eq!(id.as_str(), text);
        assert_eq!(serde_json::to_string(&id).unwrap(), wire);
        assert_eq!(format!("{id:?}"), debug);
        let ids = HashSet::from([id.clone()]);
        assert!(ids.contains(&expected));
    }

    let nfd_wire = "\"  MiXe\u{301}  \"";
    let nfd_expected = RpcId::Str("  MiXe\u{301}  ".into());
    for wire in [nfd_wire, r#""  MiXe\u0301  ""#] {
        let id: RpcId = serde_json::from_str(wire).unwrap();
        assert_eq!(id, nfd_expected);
        assert_eq!(id.as_str(), Some("  MiXe\u{301}  "));
        assert_ne!(id.as_str(), Some("  MiXé  "));
        assert_eq!(serde_json::to_string(&id).unwrap(), nfd_wire);
        let ids = HashSet::from([id.clone()]);
        assert!(ids.contains(&nfd_expected));
    }

    let distinct = HashSet::from([
        RpcId::Int(0),
        RpcId::Int(1),
        RpcId::Str("0".into()),
        RpcId::Str(" 0 ".into()),
        RpcId::Str("  MiXé  ".into()),
        RpcId::Str("  mixé  ".into()),
        RpcId::Str("  MiXe\u{301}  ".into()),
    ]);
    assert_eq!(distinct.len(), 7);

    for wire in [
        "-9223372036854775809",
        "9223372036854775808",
        "0.0",
        "1e0",
        "true",
        "false",
        "null",
        "{}",
        "[]",
        r#""\ud800""#,
        r#""\udfff""#,
    ] {
        assert!(serde_json::from_str::<RpcId>(wire).is_err(), "{wire}");
    }
}

#[test]
fn open_completion_challenge_accepts_exact_length_and_alphabet() {
    for (length, accepted) in [
        (0, false),
        (15, false),
        (16, true),
        (128, true),
        (129, false),
    ] {
        assert_eq!(
            is_valid_open_completion_challenge(&"A".repeat(length)),
            accepted,
            "length {length}"
        );
    }

    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-";
    for byte in 0u8..=127 {
        for position in [0, 7, 15] {
            let mut input = [b'X'; 16];
            input[position] = byte;
            assert_eq!(
                is_valid_open_completion_challenge(std::str::from_utf8(&input).unwrap()),
                alphabet.contains(&byte),
                "byte {byte:#04x} at position {position}"
            );
        }
    }

    for (text, accepted) in [
        ("Ax9-_ax0-BCdEF1ZQ", true),
        ("-_______________", true),
        ("_______________-", true),
        ("Ax9._ax0-BCdEF1ZQ", false),
        (" Ax9-_ax0-BCdEF1Z", false),
        ("Ax9-_ax0-BCdEF1Z ", false),
        ("Ax9-_ax0-BCdEF1Zé", false),
        ("Ax9-_ax0-BCdEF1Z\0", false),
    ] {
        assert_eq!(
            is_valid_open_completion_challenge(text),
            accepted,
            "{text:?}"
        );
    }

    let max_bad_tail = format!("{}/", "A".repeat(127));
    assert!(!is_valid_open_completion_challenge(&max_bad_tail));
    let max_bad_utf8 = format!("{}é", "A".repeat(126));
    assert!(!is_valid_open_completion_challenge(&max_bad_utf8));
    for utf8_case in [
        format!("{}é", "A".repeat(14)),
        format!("é{}", "A".repeat(14)),
        format!("{}é", "A".repeat(15)),
        format!("{}\u{200b}", "A".repeat(13)),
        format!("{}😀", "A".repeat(12)),
        format!("{}\u{3000}", "A".repeat(125)),
        format!("{}é", "A".repeat(127)),
        format!("{}e\u{301}", "A".repeat(13)),
        format!("{}e\u{301}", "A".repeat(14)),
        format!("{}e\u{301}", "A".repeat(15)),
        format!("e\u{301}{}", "A".repeat(15)),
        format!("{}e\u{301}", "A".repeat(125)),
        format!("{}e\u{301}", "A".repeat(126)),
    ] {
        assert!(
            !is_valid_open_completion_challenge(&utf8_case),
            "{utf8_case:?}"
        );
    }
}

#[test]
fn decoded_frame_kind_preserves_the_id_and_method() {
    use cma_codex_acp::{classify_message, MessageKind};

    assert_eq!(
        classify_message(Some(RpcId::Int(-7)), Some("initialize")),
        MessageKind::Request(RpcId::Int(-7), "initialize")
    );
    assert_eq!(
        classify_message(None, Some("")),
        MessageKind::Notification("")
    );
    assert_eq!(
        classify_message(Some(RpcId::Str(" 11 ".to_owned())), None),
        MessageKind::Response(RpcId::Str(" 11 ".to_owned()))
    );
    assert_eq!(
        classify_message(None, None),
        MessageKind::MissingIdAndMethod
    );
}

#[test]
fn prompt_buffer_routing_and_limits() {
    use cma_codex_acp::{buffered_frame_fits, route_prompt_frame, PromptRoute};
    use PromptRoute::{Buffer, Drop, Forward};

    for (session, identified, bound, waiting, overflow, expected) in [
        (true, false, Some(false), false, true, Forward),
        (false, false, None, true, false, Drop),
        (false, true, Some(true), false, true, Forward),
        (false, true, Some(false), true, false, Drop),
        (false, true, None, true, false, Buffer),
        (false, true, None, true, true, Drop),
        (false, true, None, false, false, Drop),
    ] {
        assert_eq!(
            route_prompt_frame(session, identified, bound, waiting, overflow),
            expected
        );
    }

    for (count, buffered, frame, expected) in [
        (127, 1_048_575, 1, true),
        (127, 1_048_575, 2, false),
        (128, 0, 0, false),
        (0, 0, 1_048_576, true),
        (0, 0, 1_048_577, false),
        (0, usize::MAX, 0, true),
        (0, usize::MAX, 1, false),
    ] {
        assert_eq!(buffered_frame_fits(count, buffered, frame), expected);
    }
}

#[test]
fn permission_selections_keep_exact_native_decisions() {
    use cma_codex_acp::translate_permission_selection;

    for (selected, option, expected) in [
        (true, Some("approved"), "accept"),
        (true, Some("approved_for_session"), "acceptForSession"),
        (true, Some("denied"), "decline"),
        (true, Some("abort"), "decline"),
        (false, Some("approved"), "cancel"),
        (true, Some("approved "), "cancel"),
        (true, Some("APPROVED"), "cancel"),
        (true, None, "cancel"),
    ] {
        assert_eq!(translate_permission_selection(selected, option), expected);
    }
}
