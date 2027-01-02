use std::collections::HashSet;

use cma_codex_acp::{
    is_valid_open_completion_challenge, is_valid_server_name, needs_history_read, plan_native_open,
    ModePreset, NativeOpenPlan, OpenKind, PendingOpen, RpcId,
};

#[test]
fn binding_server_name_spelling() {
    use cma_codex_acp::valid_binding_servers;
    let at_limit = "a".repeat(64);
    let above_limit = "a".repeat(65);
    for (name, expected) in [
        ("a-A_9", true),
        ("", false),
        ("has.dot", false),
        ("a/b", false),
        ("é", false),
        (&*at_limit, true),
        (&*above_limit, false),
    ] {
        assert_eq!(is_valid_server_name(name), expected, "{name:?}");
    }
    assert!(!valid_binding_servers(&[("ordinary", Some("http"))]));
    assert!(!valid_binding_servers(&[("cma_access", Some("stdio"))]));
    assert!(!valid_binding_servers(&[
        ("cma_access", Some("http")),
        ("cma_access", None)
    ]));
    assert!(valid_binding_servers(&[
        ("ordinary", None),
        ("cma_channel", Some("http"))
    ]));
}

#[test]
fn open_and_stop_identifiers_keep_their_wire_grammars() {
    use cma_codex_acp::{is_valid_digest, is_valid_dispatch_key, is_valid_receipt};

    let lower = "0af9".repeat(16);
    let mixed = "0Af9".repeat(16);
    assert!(is_valid_receipt(&lower));
    assert!(!is_valid_receipt(&mixed));
    assert!(!is_valid_receipt(&lower[..63]));
    assert!(is_valid_digest(&format!("v1:{lower}")));
    assert!(!is_valid_digest(&format!("v1:{mixed}")));
    assert!(!is_valid_digest(&format!("v2:{lower}")));
    assert!(is_valid_dispatch_key(&format!("cma-prompt-v1-{mixed}")));
    assert!(!is_valid_dispatch_key(&format!("cma-prompt-v2-{lower}")));
    assert!(!is_valid_dispatch_key(&format!(
        "cma-prompt-v1-{}z",
        &lower[..63]
    )));
}

#[test]
fn stop_plan_admits_only_the_first_receipt_for_the_bound_target() {
    use cma_codex_acp::{matching_fence, plan_stop, FenceTarget, StopPlan};

    for (fenced, prior, turn, key, receipt, expected) in [
        (
            false,
            None,
            "turn",
            "key",
            "first",
            StopPlan::Dispatch("first"),
        ),
        (
            false,
            Some("first"),
            "turn",
            "key",
            "first",
            StopPlan::Pending,
        ),
        (false, Some("first"), "turn", "key", "other", StopPlan::Hold),
        (true, None, "turn", "key", "first", StopPlan::Hold),
        (false, None, "other", "key", "first", StopPlan::Hold),
        (false, None, "turn", "other", "first", StopPlan::Hold),
    ] {
        assert_eq!(
            plan_stop("turn", "key", fenced, prior, turn, key, receipt),
            expected
        );
    }
    let target = || FenceTarget {
        turn: "turn",
        incarnation: "one",
        sequence: 1,
    };
    assert_eq!(
        matching_fence(target(), target(), false, Some("first")),
        Some("first")
    );
    assert_eq!(
        matching_fence(target(), target(), true, Some("first")),
        None
    );
    assert_eq!(
        matching_fence(
            target(),
            FenceTarget {
                incarnation: "two",
                ..target()
            },
            false,
            Some("first")
        ),
        None
    );
}

#[test]
fn acp_modes_keep_their_native_permission_and_sandbox_policy() {
    use cma_codex_acp::mode_from_native_policy;
    for (mode, id, approval, sandbox) in [
        (ModePreset::ReadOnly, "read-only", "on-request", "read-only"),
        (ModePreset::Auto, "auto", "on-request", "workspace-write"),
        (
            ModePreset::FullAccess,
            "full-access",
            "on-failure",
            "danger-full-access",
        ),
        (
            ModePreset::AgentFullAccess,
            "agent-full-access",
            "never",
            "danger-full-access",
        ),
    ] {
        assert_eq!(ModePreset::from_id(id), Some(mode));
        assert_eq!(mode.id(), id);
        assert_eq!(mode.approval_policy(), approval);
        assert_eq!(mode.sandbox_mode(), sandbox);
    }
    assert_eq!(ModePreset::from_id("AUTO"), None);
    for (approval, sandbox, expected) in [
        ("never", "dangerFullAccess", ModePreset::AgentFullAccess),
        ("never", "read-only", ModePreset::ReadOnly),
        ("never", "workspaceWrite", ModePreset::Auto),
        ("on-failure", "danger-full-access", ModePreset::FullAccess),
        ("on-request", "dangerFullAccess", ModePreset::Auto),
        ("", "", ModePreset::Auto),
    ] {
        assert_eq!(mode_from_native_policy(approval, sandbox), expected);
    }
}

#[test]
fn native_open_completion_plan_preserves_the_bound_session() {
    let pending = |native_calls, invalid, binding| PendingOpen {
        kind: OpenKind::Load,
        thread_id: Some("retained"),
        native_calls,
        invalid,
        binding,
        carried: Some("prior-record"),
    };
    let plan = |pending| plan_native_open(pending, OpenKind::Resume, Some("retained"), true);
    assert_eq!(
        plan(pending(0, false, Some("binding"))),
        NativeOpenPlan::Count(Some((OpenKind::Load, "binding", Some("prior-record"))))
    );
    for state in [
        pending(1, false, Some("binding")),
        pending(0, true, Some("binding")),
        pending(0, false, None),
    ] {
        assert_eq!(plan(state), NativeOpenPlan::Count(None));
    }
    assert_eq!(
        plan_native_open(
            pending(0, false, Some("binding")),
            OpenKind::Resume,
            Some("retained"),
            false
        ),
        NativeOpenPlan::Count(None)
    );
    for (kind, thread_id) in [
        (OpenKind::New, Some("retained")),
        (OpenKind::Resume, Some("another-thread")),
        (OpenKind::Resume, None),
    ] {
        assert_eq!(
            plan_native_open(pending(0, false, Some("binding")), kind, thread_id, true),
            NativeOpenPlan::Invalidate
        );
    }
}

#[test]
fn queued_opens_and_carried_records_keep_session_identity() {
    use cma_codex_acp::{queued_session_valid, record_workspace_matches, SessionVersion};

    for (invalid, closing, generation, instance, allowed) in [
        (false, false, 3, 5, true),
        (false, false, 4, 5, false),
        (false, false, 3, 6, false),
        (true, false, 3, 5, false),
        (false, true, 3, 5, false),
    ] {
        assert_eq!(
            queued_session_valid(
                invalid,
                closing,
                SessionVersion {
                    generation: 3,
                    instance: 5
                },
                SessionVersion {
                    generation,
                    instance
                }
            ),
            allowed
        );
    }
    assert!(record_workspace_matches(
        "/home/current",
        Some("/home/current")
    ));
    assert!(!record_workspace_matches(
        "/home/current",
        Some("/home/other")
    ));
    assert!(!record_workspace_matches("/home/current", None));
}

#[test]
fn history_read_is_only_for_load_without_inline_turns() {
    for (kind, has_inline_turns, expected) in [
        (OpenKind::New, false, false),
        (OpenKind::New, true, false),
        (OpenKind::Resume, false, false),
        (OpenKind::Resume, true, false),
        (OpenKind::Load, false, true),
        (OpenKind::Load, true, false),
    ] {
        assert_eq!(needs_history_read(kind, has_inline_turns), expected);
    }
}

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
        (0, 1_048_576, 0, true),
        (0, 1_048_577, 0, true),
        (0, usize::MAX, 0, true),
        (0, usize::MAX, 1, false),
    ] {
        assert_eq!(buffered_frame_fits(count, buffered, frame), expected);
    }
    let empty = cma_codex_acp::PromptBufferBytes::empty();
    assert!(empty.admit_frame(0, 1_048_577).is_none());
    let full = empty.admit_frame(0, 1_048_576).unwrap();
    assert!(full.admit_frame(1, 1).is_none());
    assert!(full.admit_frame(1, 0).is_some());
    assert!(cma_codex_acp::matches_bound_turn(
        (Some("thread"), Some("turn")),
        ("thread", "turn")
    ));
    assert!(!cma_codex_acp::matches_bound_turn(
        (Some("other"), Some("turn")),
        ("thread", "turn")
    ));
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

#[test]
fn open_effects_bind_removal_liveness_and_count() {
    use cma_codex_acp::{counted_native_open, keep_open_record, native_open_effects};

    let selected = native_open_effects(Some("current"), true, false);
    assert_eq!(selected.remove_thread, Some("current"));
    assert!(selected.alive);
    assert!(!native_open_effects(Some("current"), true, true).alive);
    assert!(!native_open_effects(None, false, false).alive);
    assert!(!keep_open_record("current", "current"));
    assert!(keep_open_record("other", "current"));
    assert_eq!(counted_native_open(0), 1);
    assert_eq!(counted_native_open(1), 2);
    assert_eq!(counted_native_open(usize::MAX), usize::MAX);
}

#[test]
fn load_effects_select_native_history_provider_and_title() {
    use cma_codex_acp::{
        configured_provider, has_session_title, plan_session_load, select_opened_thread, OpenKind,
    };

    let startup = plan_session_load(OpenKind::Resume, Some(true));
    assert!(!startup.fetch_models && !startup.defer_metadata && !startup.publish_history);
    let load = plan_session_load(OpenKind::Load, None);
    assert!(load.fetch_models && load.defer_metadata && load.publish_history);
    let resume = plan_session_load(OpenKind::Resume, Some(false));
    assert!(resume.fetch_models && resume.defer_metadata && !resume.publish_history);
    assert_eq!(select_opened_thread(Some(1), Some(2)), Some(1));
    assert_eq!(select_opened_thread(None, Some(2)), Some(2));
    assert_eq!(configured_provider(Some("")), None);
    assert_eq!(configured_provider(Some("custom")), Some("custom"));
    assert!(!has_session_title(Some("New Agent")));
    assert!(!has_session_title(Some("")));
    assert!(has_session_title(Some("first conversation")));
}

#[test]
fn observed_prompt_and_permission_are_bound_to_exact_native_text() {
    use cma_codex_acp::{
        route_observed_prompt, translate_observed_permission, PromptBufferBytes, PromptRoute,
    };

    assert_eq!(
        translate_observed_permission(Some("selected"), Some("approved")),
        "accept"
    );
    assert_eq!(
        translate_observed_permission(Some("Selected"), Some("approved")),
        "cancel"
    );
    assert_eq!(
        route_observed_prompt(
            "Warning",
            cma_codex_acp::SESSION_METHODS,
            None,
            None,
            None,
            false,
            true
        ),
        PromptRoute::Drop,
    );
    assert_eq!(
        route_observed_prompt(
            "warning",
            cma_codex_acp::SESSION_METHODS,
            None,
            None,
            None,
            false,
            true
        ),
        PromptRoute::Forward
    );
    assert_eq!(
        route_observed_prompt(
            "warning",
            cma_codex_acp::SESSION_METHODS,
            None,
            Some("t"),
            None,
            true,
            false
        ),
        PromptRoute::Drop
    );
    use cma_codex_acp::{prompt_frame_size, push_prompt_frame, BufferedPrompt};
    let start = BufferedPrompt {
        frames: vec![0; 127],
        bytes: PromptBufferBytes::empty(),
        overflowed: false,
    };
    let full = push_prompt_frame(start, prompt_frame_size(Some(1_048_575), 1), 1);
    assert_eq!(full.frames.len(), 128);
    assert_eq!(full.frames[127], 1);
    assert!(!full.overflowed);
    let overflow = push_prompt_frame(full, 0, 2);
    assert!(overflow.frames.is_empty());
    assert!(overflow.overflowed);
}

#[test]
fn open_queue_counts_and_limits() {
    use cma_codex_acp::{
        evict_open_record, native_work_blocks_open, plan_close_open, release_open_slot,
        reserve_open_slot, CloseOpenPlan,
    };

    assert_eq!(reserve_open_slot(31, 32), Some(32));
    assert_eq!(reserve_open_slot(32, 32), None);
    assert_eq!(reserve_open_slot(usize::MAX, usize::MAX), None);
    assert_eq!(release_open_slot(32), 31);
    assert_eq!(release_open_slot(1), 0);
    assert_eq!(release_open_slot(0), 0);
    assert!(!native_work_blocks_open(0));
    assert!(native_work_blocks_open(1));
    assert!(!evict_open_record(31, 32));
    assert!(evict_open_record(32, 32));

    assert_eq!(
        plan_close_open(Some("other"), "closed", 63, 64),
        CloseOpenPlan {
            remember_closed_id: true,
            invalidate: false
        },
    );
    assert_eq!(
        plan_close_open(Some("closed"), "closed", 63, 64),
        CloseOpenPlan {
            remember_closed_id: true,
            invalidate: true
        },
    );
    assert_eq!(
        plan_close_open(None, "closed", 64, 64),
        CloseOpenPlan {
            remember_closed_id: false,
            invalidate: true
        },
    );
}

#[test]
fn loaded_inventory_has_no_threads_or_cursor() {
    use cma_codex_acp::{loaded_inventory_empty, needs_loaded_inventory};

    assert!(!needs_loaded_inventory(OpenKind::New, false));
    assert!(needs_loaded_inventory(OpenKind::Load, false));
    assert!(needs_loaded_inventory(OpenKind::Resume, false));
    assert!(!needs_loaded_inventory(OpenKind::Resume, true));
    assert!(loaded_inventory_empty(Some(0), true));
    assert!(!loaded_inventory_empty(Some(0), false));
    assert!(!loaded_inventory_empty(Some(1), true));
    assert!(!loaded_inventory_empty(None, true));
}

#[test]
fn open_evidence_binds_native_result() {
    use cma_codex_acp::{
        can_install_open_session, carry_open_record, generation_target, record_native_result,
        NativeOpenResult,
    };

    assert_eq!(generation_target(OpenKind::New, Some("thread")), None);
    assert_eq!(
        generation_target(OpenKind::Load, Some("thread")),
        Some("thread")
    );
    assert_eq!(generation_target(OpenKind::Resume, None), None);
    assert!(carry_open_record(Some("v1:one"), "v1:one"));
    assert!(!carry_open_record(Some("v1:two"), "v1:one"));
    assert!(!carry_open_record(None, "v1:one"));
    assert!(can_install_open_session(None, "new"));
    assert!(can_install_open_session(Some("old"), "old"));
    assert!(!can_install_open_session(Some("old"), "new"));

    assert_eq!(
        record_native_result(None, Some("new"), Some("/repo"), Some("/repo")),
        NativeOpenResult {
            session: Some("new"),
            complete: true
        },
    );
    assert_eq!(
        record_native_result(Some("old"), Some("new"), Some("/repo"), Some("/other")),
        NativeOpenResult {
            session: Some("old"),
            complete: false
        },
    );
    assert_eq!(
        record_native_result(None, None, Some("/repo"), Some("/repo")),
        NativeOpenResult {
            session: None,
            complete: false
        },
    );
    assert_eq!(
        record_native_result(None, Some("new"), None, None),
        NativeOpenResult {
            session: Some("new"),
            complete: false
        },
    );
}

#[test]
fn open_publication_requires_the_installed_session() {
    use cma_codex_acp::{
        publish_open_workspace, CompletedOpen, OpenSessionObservation, SessionVersion,
    };

    let publish = |generation, instance, cwd, closed| {
        publish_open_workspace(
            CompletedOpen {
                session: Some("thread"),
                native_session: Some("thread"),
                requested_generation: Some(3),
                installed_instance: Some(7),
                binding_cwd: "/repo",
                carried_cwd: Some("/original"),
                eligible: true,
                invalid: false,
                native_complete: true,
                native_calls: 1,
                installs: 1,
            },
            OpenSessionObservation {
                id: "thread",
                cwd,
                version: SessionVersion {
                    generation,
                    instance,
                },
                exists: true,
                closing: false,
                closed_during_open: closed,
            },
            true,
            false,
        )
    };
    assert_eq!(publish(3, 7, Some("/repo"), false), Some("/original"));
    assert_eq!(publish(4, 7, Some("/repo"), false), None);
    assert_eq!(publish(3, 8, Some("/repo"), false), None);
    assert_eq!(publish(3, 7, Some("/different"), false), None);
    assert_eq!(publish(3, 7, Some("/repo"), true), None);
}

#[test]
fn finish_open_records_the_exact_plan() {
    use cma_codex_acp::{
        plan_finish_open, CompletedOpen, OpenFinish, OpenFinishEvidence, OpenSessionObservation,
        SessionVersion,
    };

    let order = ["oldest", "thread", "kept", "thread", "last"];
    let evidence = |name, binding: bool, generation| OpenFinishEvidence::Probed {
        opening: binding.then(|| CompletedOpen {
            session: Some("thread"),
            native_session: Some("thread"),
            requested_generation: Some(3),
            installed_instance: Some(7),
            binding_cwd: "/repo",
            carried_cwd: Some("/original"),
            eligible: true,
            invalid: false,
            native_complete: true,
            native_calls: 1,
            installs: 1,
        }),
        session: OpenSessionObservation {
            id: name,
            cwd: Some("/repo"),
            version: SessionVersion {
                generation,
                instance: 7,
            },
            exists: true,
            closing: false,
            closed_during_open: false,
        },
    };
    let plan =
        |state, records, order: &[&str]| plan_finish_open(state, true, false, records, 32, order);
    assert!(matches!(
        plan(OpenFinishEvidence::Absent, 32, &order),
        OpenFinish::Skip
    ));
    assert!(matches!(
        plan(OpenFinishEvidence::Unprobed, 32, &order),
        OpenFinish::Probe
    ));
    assert!(matches!(
        plan(evidence("thread", false, 3), 32, &order),
        OpenFinish::Skip
    ));
    assert!(matches!(
        plan(evidence("foreign", true, 3), 32, &order),
        OpenFinish::Skip
    ));
    assert!(matches!(
        plan(evidence("thread", true, 4), 32, &order),
        OpenFinish::Skip
    ));
    for (records, evicted, positions) in [
        (31, None, vec![0, 2, 4]),
        (32, Some(0), vec![2, 4]),
        (33, Some(0), vec![2, 4]),
    ] {
        let OpenFinish::Publish {
            workspace,
            evict_front,
            retain,
        } = plan(evidence("thread", true, 3), records, &order)
        else {
            panic!("exact open must publish");
        };
        assert_eq!(workspace, "/original");
        assert_eq!(evict_front, evicted);
        assert_eq!(retain, positions);
    }
    assert!(matches!(
        plan(evidence("thread", true, 3), 32, &[]),
        OpenFinish::Publish { evict_front: None, retain, .. } if retain.is_empty()
    ));
}

#[test]
fn open_query_requires_exact_action_and_binding() {
    use cma_codex_acp::{open_query, read_open_record, OpenQuery};

    assert_eq!(open_query(Some("support")), OpenQuery::Support);
    assert_eq!(open_query(Some("current")), OpenQuery::Current);
    assert_eq!(open_query(Some("read")), OpenQuery::Read);
    assert_eq!(open_query(Some("Read")), OpenQuery::Invalid);
    assert_eq!(open_query(None), OpenQuery::Invalid);
    assert!(read_open_record("v1:one", "v1:one"));
    assert!(!read_open_record("v1:one", "v1:two"));
}

#[test]
fn credentials_are_bound_to_the_previous_account() {
    use cma_codex_acp::{credential_mode, CredentialMode};

    assert_eq!(
        credential_mode(Some("warm"), false, None, None, None),
        CredentialMode::Warm
    );
    assert_eq!(
        credential_mode(Some("warm"), true, None, None, None),
        CredentialMode::Refuse
    );
    assert_eq!(
        credential_mode(Some("warm"), false, Some("account-a"), None, None),
        CredentialMode::Refuse,
    );
    assert_eq!(
        credential_mode(
            Some("subscription"),
            true,
            Some("account-a"),
            Some("opaque"),
            Some("account-a")
        ),
        CredentialMode::Subscription,
    );
    assert_eq!(
        credential_mode(
            Some("subscription"),
            true,
            Some("account-a"),
            Some("opaque"),
            Some("account-b")
        ),
        CredentialMode::Refuse,
    );
    assert_eq!(
        credential_mode(
            Some("subscription"),
            true,
            None,
            Some(""),
            Some("account-a")
        ),
        CredentialMode::Refuse,
    );
    assert_eq!(
        credential_mode(Some("subscription"), true, None, Some("opaque"), Some("")),
        CredentialMode::Refuse,
    );
}

#[test]
fn login_outcome_and_method_keep_protocol_precedence() {
    use cma_codex_acp::{
        login_declined, login_method, login_outcome, select_login_field, LoginMethod,
    };

    assert_eq!(login_outcome(Some(true), Some("ignored")), Ok(()));
    assert_eq!(
        login_outcome(Some(false), Some("provided")),
        Err("provided")
    );
    assert_eq!(login_outcome(None, None), Err("Authentication failed"));
    assert!(login_declined(Some("decline")));
    assert!(!login_declined(Some("Decline")));
    assert!(!login_declined(None));
    assert_eq!(
        login_method(Some("chatgpt-α-device-code".as_bytes())),
        LoginMethod::DeviceCode
    );
    assert_eq!(login_method(Some(b"xchatgpty")), LoginMethod::ChatGpt);
    assert_eq!(login_method(Some(b"ChatGPT")), LoginMethod::Unsupported);
    assert_eq!(login_method(None), LoginMethod::Missing);
    assert_eq!(
        select_login_field(Some(None), Some(Some("second")), Some(Some("third"))),
        Some(None)
    );
    assert_eq!(
        select_login_field(None, Some("second"), Some("third")),
        Some("second")
    );
    assert_eq!(select_login_field(None, None, Some("third")), Some("third"));
    assert_eq!(select_login_field::<&str>(None, None, None), None);
}

#[test]
fn account_cache_and_status_use_the_observed_kind() {
    use cma_codex_acp::{account_status, should_fetch_account, AccountStatus};

    assert_eq!(account_status(Some("chatgpt")), AccountStatus::ChatGpt);
    assert_eq!(account_status(Some("apiKey")), AccountStatus::ApiKey);
    assert_eq!(
        account_status(Some("ApiKey")),
        AccountStatus::Unauthenticated
    );
    assert_eq!(account_status(None), AccountStatus::Unauthenticated);
    assert!(should_fetch_account(false));
    assert!(!should_fetch_account(true));
}

#[test]
fn mcp_transport_distinguishes_fields_and_refusals() {
    use cma_codex_acp::{plan_mcp_server, McpServerFields, McpServerPlan};

    assert_eq!(plan_mcp_server(None), McpServerPlan::MissingObject);
    assert_eq!(
        plan_mcp_server(Some(McpServerFields {
            name: None,
            transport: Some("sse"),
            url: None,
            command: None,
        })),
        McpServerPlan::MissingName
    );
    assert_eq!(
        plan_mcp_server(Some(McpServerFields {
            name: Some("one"),
            transport: None,
            url: None,
            command: Some("run"),
        })),
        McpServerPlan::Stdio { command: "run" }
    );
    assert_eq!(
        plan_mcp_server(Some(McpServerFields {
            name: Some("one"),
            transport: Some("stdio"),
            url: Some("ignored"),
            command: None,
        })),
        McpServerPlan::MissingCommand
    );
    assert_eq!(
        plan_mcp_server(Some(McpServerFields {
            name: Some("cma_access"),
            transport: Some("http"),
            url: None,
            command: Some("ignored"),
        })),
        McpServerPlan::MissingHttpUrl
    );
    assert_eq!(
        plan_mcp_server(Some(McpServerFields {
            name: Some("cma_access"),
            transport: Some("http"),
            url: Some("https://example.test"),
            command: None,
        })),
        McpServerPlan::Http {
            url: "https://example.test",
            required: true
        }
    );
    assert_eq!(
        plan_mcp_server(Some(McpServerFields {
            name: Some("other"),
            transport: Some("http"),
            url: Some("https://example.test"),
            command: None,
        })),
        McpServerPlan::Http {
            url: "https://example.test",
            required: false
        }
    );
    assert_eq!(
        plan_mcp_server(Some(McpServerFields {
            name: Some("cma_access"),
            transport: Some("HTTP"),
            url: Some("https://example.test"),
            command: None,
        })),
        McpServerPlan::Unsupported("HTTP")
    );
}

#[test]
fn mcp_config_handles_header_and_env_presence() {
    use cma_codex_acp::{include_mcp_config, require_http_header, stdio_env_pair, HeaderRefusal};

    assert_eq!(require_http_header(None), Err(HeaderRefusal::MissingObject));
    assert_eq!(
        require_http_header(Some((None, None))),
        Err(HeaderRefusal::MissingName)
    );
    assert_eq!(
        require_http_header(Some((Some("X"), None))),
        Err(HeaderRefusal::MissingValue)
    );
    assert_eq!(
        require_http_header(Some((Some("X"), Some("")))),
        Ok(("X", ""))
    );
    assert_eq!(
        stdio_env_pair(Some("KEY"), Some("value")),
        Some(("KEY", "value"))
    );
    assert_eq!(stdio_env_pair(Some("KEY"), None), None);
    assert_eq!(stdio_env_pair(None, Some("value")), None);
    assert!(!include_mcp_config(0));
    assert!(include_mcp_config(1));
}

#[test]
fn login_segment_checks_exact_positions() {
    use cma_codex_acp::{has_method_segment, matches_method_segment};

    assert!(has_method_segment(b"abc", b"bc"));
    assert!(!has_method_segment(b"abc", b"cb"));
    assert!(has_method_segment(b"", b""));
    assert!(!has_method_segment(b"ab", b"abc"));
    assert!(matches_method_segment(b"abc", b"bc", 1));
    assert!(!matches_method_segment(b"abc", b"bc", 0));
    assert!(!matches_method_segment(b"abc", b"bc", 2));
    assert!(matches_method_segment(b"abc", b"", 3));
    assert!(!matches_method_segment(b"abc", b"", 4));
}

#[test]
fn startup_preserves_the_initialized_process() {
    use cma_codex_acp::{init_can_read, init_finished, init_process, init_should_queue, InitPhase};

    assert!(init_should_queue(&InitPhase::<u64>::Idle));
    assert!(init_should_queue(&InitPhase::<u64>::Failed));
    assert!(!init_should_queue(&InitPhase::<u64>::Starting));
    assert!(!init_should_queue(&InitPhase::Ready(7u64)));
    assert_eq!(init_finished(Ok(7u64)), InitPhase::Ready(7u64));
    assert_eq!(init_finished::<u64>(Err(())), InitPhase::Failed);
    assert!(!init_can_read(&InitPhase::<u64>::Starting));
    assert!(init_can_read(&InitPhase::Ready(7u64)));
    assert!(init_can_read(&InitPhase::<u64>::Failed));
    assert_eq!(init_process(InitPhase::Ready(7)), Some(7));
    assert_eq!(init_process(InitPhase::<u64>::Failed), None);
}

#[test]
fn session_admission_preserves_close_fences_and_refusal_order() {
    use cma_codex_acp::{
        purge_completed_persist, release_close_fence, session_access, session_closing,
        session_probe, ReleasedCloseFence, SessionAccess, SessionProbeFields,
    };

    assert_eq!(session_access(true, Some(false)), SessionAccess::Refreshing);
    assert_eq!(session_access(true, None), SessionAccess::Refreshing);
    assert_eq!(session_access(false, None), SessionAccess::ObserveSession);
    assert_eq!(session_access(false, Some(false)), SessionAccess::Missing);
    assert_eq!(session_access(false, Some(true)), SessionAccess::Allowed);
    assert!(!session_closing(None));
    assert!(!session_closing(Some(0)));
    assert!(session_closing(Some(1)));
    assert_eq!(release_close_fence(Some(2)), ReleasedCloseFence::Keep(1));
    assert_eq!(release_close_fence(Some(1)), ReleasedCloseFence::Remove);
    assert_eq!(release_close_fence(Some(0)), ReleasedCloseFence::Remove);
    assert_eq!(release_close_fence(None), ReleasedCloseFence::Missing);
    assert!(purge_completed_persist(Some(true)));
    assert!(!purge_completed_persist(Some(false)));
    assert!(!purge_completed_persist(None));
    assert_eq!(
        session_probe(Some(("/repo", 7)), Some(4), false),
        SessionProbeFields {
            exists: true,
            cwd: Some("/repo"),
            instance: 7,
            generation: 4,
            closing: false,
        }
    );
    assert_eq!(
        session_probe(None, Some(8), true),
        SessionProbeFields {
            exists: false,
            cwd: None,
            instance: 0,
            generation: 8,
            closing: true,
        }
    );
    assert_eq!(
        session_probe(None, None, false),
        SessionProbeFields {
            exists: false,
            cwd: None,
            instance: 0,
            generation: 0,
            closing: false,
        }
    );
}

#[test]
fn session_bridge_uses_native_method_spelling() {
    use cma_codex_acp::{provider_request, session_config, ProviderRequest, SessionConfig};

    assert_eq!(
        provider_request("account/chatgptAuthTokens/refresh"),
        ProviderRequest::Refresh
    );
    assert_eq!(
        provider_request("item/commandExecution/requestApproval"),
        ProviderRequest::Approval("item/commandExecution/requestApproval")
    );
    assert_eq!(
        provider_request("item/fileChange/requestApproval"),
        ProviderRequest::Approval("item/fileChange/requestApproval")
    );
    assert_eq!(
        provider_request("item/fileChange/requestApproval "),
        ProviderRequest::Unknown("item/fileChange/requestApproval ")
    );
    assert_eq!(
        session_config("reasoning_effort"),
        SessionConfig::ReasoningEffort
    );
    assert_eq!(session_config("model"), SessionConfig::Model);
    assert_eq!(session_config("MODEL"), SessionConfig::Unknown("MODEL"));
}

#[test]
fn session_effort_checks_current_model() {
    use cma_codex_acp::{allows_reasoning_effort, first_exact_name};

    assert_eq!(
        first_exact_name(&["other", "target", "target"], "target"),
        Some(1)
    );
    assert_eq!(
        first_exact_name(&["other", "target", "target"], "missing"),
        None
    );
    assert!(allows_reasoning_effort(None, "xhigh"));
    assert!(!allows_reasoning_effort(None, "extra"));
    assert!(allows_reasoning_effort(Some(&[]), "extra"));
    assert!(allows_reasoning_effort(Some(&["low", "extra"]), "extra"));
    assert!(!allows_reasoning_effort(Some(&["low", "medium"]), "extra"));
}

#[test]
fn session_init_and_current_instance_are_checked() {
    use cma_codex_acp::{initialize_admitted, same_session_instance};

    assert!(initialize_admitted(false));
    assert!(!initialize_admitted(true));
    assert!(same_session_instance(17, 17));
    assert!(!same_session_instance(17, 18));
}
