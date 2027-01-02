use cma_codex_acp::{is_valid_server_name, ModePreset,
    buffered_frame_fits, classify_message, is_valid_open_completion_challenge,
    open_completion_challenge_rule, route_prompt_frame, rpc_id_text_rule, MessageKind, PromptRoute, RpcId,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

#[path = "session_open_client.rs"]
mod session_open;
#[path = "open_evidence_client.rs"]
mod open_evidence;
#[path = "auth_client.rs"]
mod auth;
#[path = "mcp_client.rs"]
mod mcp;
#[path = "session_client.rs"]
mod session_rules;

verus! {

pub fn auto_retains_explicit_approval_and_workspace_confinement() {
    let approval = ModePreset::Auto.approval_policy();
    let sandbox = ModePreset::Auto.sandbox_mode();
    assert(approval@ == "on-request"@); // checks approval_policy_rule as approval-policy with auto_retains_explicit_approval_and_workspace_confinement in acp_modes_keep_their_native_permission_and_sandbox_policy
    assert(sandbox@ == "workspace-write"@); // checks sandbox_mode_rule as sandbox-mode with auto_retains_explicit_approval_and_workspace_confinement in acp_modes_keep_their_native_permission_and_sandbox_policy
}

pub fn mode_id_is_exact() {
    let parsed = ModePreset::from_id("auto");
    let id = ModePreset::Auto.id();
    assert(parsed == Some(ModePreset::Auto)); // checks mode_id_rule as mode-id-parse with mode_id_is_exact in acp_modes_keep_their_native_permission_and_sandbox_policy
    assert(id@ == "auto"@); // checks mode_id_format_rule as mode-id-format with mode_id_is_exact in acp_modes_keep_their_native_permission_and_sandbox_policy
}

pub fn native_mode_needs_exact_sandbox_and_approval() {
    let agent = cma_codex_acp::mode_from_native_policy("never", "dangerFullAccess");
    let fallback = cma_codex_acp::mode_from_native_policy("never", "workspaceWrite");
    assert(agent == ModePreset::AgentFullAccess && fallback == ModePreset::Auto); // checks default_mode_rule as native-mode with native_mode_needs_exact_sandbox_and_approval in acp_modes_keep_their_native_permission_and_sandbox_policy
}

pub fn server_names_have_bounded_ascii_spelling(name: &str) {
    let valid = is_valid_server_name(name);
    let ghost bytes = name.spec_bytes();
    let ghost spelling = forall |i: int| 0 <= i < bytes.len() ==> {
        let byte = #[trigger] bytes[i];
        (65 <= byte <= 90) || (97 <= byte <= 122) || (48 <= byte <= 57) || byte == 95 || byte == 45
    };
    assert(valid == (bytes.len() > 0 && bytes.len() <= 64 && spelling)); // checks server_name_rule as server-name with server_names_have_bounded_ascii_spelling in binding_server_name_spelling
}

pub fn binding_requires_a_protected_http_server() {
    let ordinary: &[(&str, Option<&str>)] = &[("ordinary", Some("http"))];
    let approved = cma_codex_acp::valid_binding_servers(ordinary);
    assert(!approved); // checks binding_servers_rule as binding-servers with binding_requires_a_protected_http_server in binding_server_name_spelling
}

pub fn turn_routing_checks_both_identifiers() {
    let right = cma_codex_acp::matches_bound_turn((Some("thread"), Some("turn")), ("thread", "turn"));
    let wrong = cma_codex_acp::matches_bound_turn((Some("different"), Some("turn")), ("thread", "turn"));
    assert(right && !wrong); // checks turn_identity_rule as turn-identity with turn_routing_checks_both_identifiers in prompt_buffer_routing_and_limits
}

pub fn receipt_uses_lowercase_hex(value: &str) {
    let valid = cma_codex_acp::is_valid_receipt(value);
    let ghost bytes = value.spec_bytes();
    let ghost exact = bytes.len() == 64 && forall |i: int| 0 <= i < bytes.len() ==> {
        let b = #[trigger] bytes[i];
        (b'0' <= b <= b'9') || (b'a' <= b <= b'f')
    };
    assert(valid == exact); // checks receipt_rule as stop-receipt with receipt_uses_lowercase_hex in open_and_stop_identifiers_keep_their_wire_grammars
}

pub fn digest_requires_an_exact_version(value: &str) {
    let valid = cma_codex_acp::is_valid_digest(value);
    let ghost bytes = value.spec_bytes();
    let ghost suffix = bytes.skip(3);
    let ghost exact = bytes.len() == 67 && bytes.take(3) =~= seq![b'v', b'1', b':']
        && forall |i: int| 0 <= i < suffix.len() ==> {
            let b = #[trigger] suffix[i];
            (b'0' <= b <= b'9') || (b'a' <= b <= b'f')
        };
    assert(valid == exact); // checks binding_digest_rule as binding-digest with digest_requires_an_exact_version in open_and_stop_identifiers_keep_their_wire_grammars
}

pub fn dispatch_key_preserves_ascii_hex(value: &str) {
    let valid = cma_codex_acp::is_valid_dispatch_key(value);
    let ghost bytes = value.spec_bytes();
    let ghost suffix = bytes.skip(14);
    let ghost exact = bytes.len() == 78 && bytes.take(14) =~= seq![b'c', b'm', b'a', b'-', b'p', b'r', b'o', b'm', b'p', b't', b'-', b'v', b'1', b'-']
        && forall |i: int| 0 <= i < suffix.len() ==> {
            let b = #[trigger] suffix[i];
            (b'0' <= b <= b'9') || (b'a' <= b <= b'f') || (b'A' <= b <= b'F')
        };
    assert(valid == exact); // checks dispatch_key_rule as dispatch-key with dispatch_key_preserves_ascii_hex in open_and_stop_identifiers_keep_their_wire_grammars
}

pub fn stop_only_records_the_first_matching_receipt() {
    use cma_codex_acp::{plan_stop, StopPlan};
    let first = plan_stop("turn", "key", false, None, "turn", "key", "first");
    let same = plan_stop("turn", "key", false, Some("first"), "turn", "key", "first");
    let conflict = plan_stop("turn", "key", false, Some("first"), "turn", "key", "other");
    assert(conflict == StopPlan::Hold); // checks stop_plan_rule as stop-plan with stop_only_records_the_first_matching_receipt in stop_plan_admits_only_the_first_receipt_for_the_bound_target
    assert(match first {
        StopPlan::Dispatch(recorded) => recorded@ == "first"@,
        _ => false,
    });
    assert(same == StopPlan::Pending);
}

pub fn exact_prompt_stop_preserves_one_prompt(key: &str, other: &str)
    requires key@ != other@,
{
    use cma_codex_acp::{plan_exact_prompt_stop, ExactPromptStop};
    let matching = plan_exact_prompt_stop(Some(key), key, true, false, false);
    let foreign = plan_exact_prompt_stop(Some(key), other, true, false, false);
    let repeated = plan_exact_prompt_stop(Some(key), key, true, false, true);
    let ended = plan_exact_prompt_stop(Some(key), key, false, false, false);
    let absent = plan_exact_prompt_stop(None, key, true, false, false);
    let bound = plan_exact_prompt_stop(Some(key), key, true, true, true);
    assert(foreign == ExactPromptStop::Hold); // checks exact_prompt_stop_rule as exact-prompt-stop with exact_prompt_stop_preserves_one_prompt in exact_prompt_stop_uses_the_original_key_and_cancellation_state
    assert(matching == ExactPromptStop::Cancel && repeated == ExactPromptStop::Hold);
    assert(ended == ExactPromptStop::Hold && absent == ExactPromptStop::Hold);
    assert(bound == ExactPromptStop::Seal);
}

pub fn only_the_matching_unconsumed_fence_returns_a_receipt() {
    use cma_codex_acp::{matching_fence, FenceTarget};
    let mismatch = matching_fence(
        FenceTarget { turn: "turn", incarnation: "one", sequence: 1 },
        FenceTarget { turn: "turn", incarnation: "two", sequence: 1 },
        false, Some("receipt"),
    );
    assert(mismatch.is_none()); // checks fence_matches_rule as stop-fence with only_the_matching_unconsumed_fence_returns_a_receipt in stop_plan_admits_only_the_first_receipt_for_the_bound_target
}

pub fn check_rpc_id_text(id: &RpcId) {
    let text = id.as_str();
    let ghost observed = match text {
        Some(value) => Some(value@),
        None => None,
    };
    let ghost expected = match id {
        RpcId::Str(value) => Some(value@),
        RpcId::Int(_) => None,
    };
    assert(observed == expected); // checks rpc_id_text_rule with check_rpc_id_text in rpc_ids_keep_wire_type_and_text
}

pub fn check_rpc_id_text_literals() {
    proof {
        reveal_strlit("");
        reveal_strlit(" 007 ");
        reveal_strlit(" 008 ");
        reveal_strlit("007");
        reveal_strlit("  MiXé  ");
        reveal_strlit("  MiXe  ");
        reveal_strlit("  mixé  ");
        reveal_strlit("  MiXe\u{301}  ");
        reveal_strlit("MiXé");
    }
    let empty = RpcId::Str("".to_owned());
    let padded = RpcId::Str(" 007 ".to_owned());
    let utf8 = RpcId::Str("  MiXé  ".to_owned());
    assert(rpc_id_text_rule(&RpcId::Int(0), None));
    assert(rpc_id_text_rule(&RpcId::Int(i64::MIN), None));
    assert(rpc_id_text_rule(&RpcId::Int(i64::MAX), None));
    assert(!rpc_id_text_rule(&RpcId::Int(0), Some("")));
    assert(!rpc_id_text_rule(&RpcId::Int(0), Some("0")));
    assert(!rpc_id_text_rule(&RpcId::Int(i64::MIN), Some("")));
    assert(!rpc_id_text_rule(&RpcId::Int(i64::MAX), Some("")));
    assert(rpc_id_text_rule(&empty, Some("")));
    assert(!rpc_id_text_rule(&empty, None));
    assert(rpc_id_text_rule(&padded, Some(" 007 ")));
    assert(!rpc_id_text_rule(&padded, None));
    assert(!rpc_id_text_rule(&padded, Some("007")));
    assert(!rpc_id_text_rule(&padded, Some(" 008 ")));
    assert(rpc_id_text_rule(&utf8, Some("  MiXé  ")));
    assert(!rpc_id_text_rule(&utf8, None));
    assert(!rpc_id_text_rule(&utf8, Some("MiXé")));
    assert(!rpc_id_text_rule(&utf8, Some("  MiXe  ")));
    assert(!rpc_id_text_rule(&utf8, Some("  mixé  ")));
    assert(!rpc_id_text_rule(&utf8, Some("  MiXe\u{301}  ")));
    let nfd = RpcId::Str("  MiXe\u{301}  ".to_owned());
    assert(rpc_id_text_rule(&nfd, Some("  MiXe\u{301}  ")));
    assert(!rpc_id_text_rule(&nfd, None));
    assert(!rpc_id_text_rule(&nfd, Some("  MiXé  ")));
    let int_text = RpcId::Int(0).as_str();
    assert(int_text is None);
    let utf8_text = utf8.as_str();
    assert(match utf8_text {
        Some(actual) => actual@ != "  MiXe\u{301}  "@,
        None => false,
    });
    let nfd_text = nfd.as_str();
    assert(match nfd_text {
        Some(actual) => actual@ == "  MiXe\u{301}  "@,
        None => false,
    });
}

pub fn check_open_completion_challenge(challenge: &str) {
    let accepted = is_valid_open_completion_challenge(challenge);
    let ghost bytes = challenge.spec_bytes();
    let ghost invalid = exists |i: int| 0 <= i < bytes.len()
        && !(b'A' <= #[trigger] bytes[i] <= b'Z' || b'a' <= bytes[i] <= b'z'
            || b'0' <= bytes[i] <= b'9' || bytes[i] == b'_' || bytes[i] == b'-');
    assert(accepted == (15 < bytes.len() && bytes.len() < 129 && !invalid)); // checks open_completion_challenge_rule with check_open_completion_challenge in open_completion_challenge_accepts_exact_length_and_alphabet
}

proof fn open_completion_challenge_examples() {
    let minimum = Seq::new(16, |_: int| b'A');
    let maximum = Seq::new(128, |_: int| b'9');
    assert(!open_completion_challenge_rule(minimum.drop_last()));
    assert(open_completion_challenge_rule(minimum));
    assert(open_completion_challenge_rule(maximum));
    assert(!open_completion_challenge_rule(maximum.push(b'0')));
    let delimiter = maximum.update(127, b'/');
    assert(delimiter[127] == b'/');
    assert(!open_completion_challenge_rule(delimiter));
    let utf8_min = minimum.update(14, 0xc3u8).update(15, 0xa9u8);
    assert(utf8_min[14] == 0xc3u8);
    assert(!open_completion_challenge_rule(utf8_min));
    let utf8_max = maximum.update(126, 0xc3u8).update(127, 0xa9u8);
    assert(utf8_max[126] == 0xc3u8);
    assert(!open_completion_challenge_rule(utf8_max));
    let invalid_utf8_min = minimum.update(15, 0x80u8);
    assert(invalid_utf8_min[15] == 0x80u8);
    assert(!open_completion_challenge_rule(invalid_utf8_min));
    let invalid_utf8_max = maximum.update(127, 0xffu8);
    assert(invalid_utf8_max[127] == 0xffu8);
    assert(!open_completion_challenge_rule(invalid_utf8_max));
    let nfd_min = minimum.update(13, b'e').update(14, 0xccu8).update(15, 0x81u8);
    assert(nfd_min[14] == 0xccu8);
    assert(!open_completion_challenge_rule(nfd_min));
    let nfd_max = maximum.update(125, b'e').update(126, 0xccu8).update(127, 0x81u8);
    assert(nfd_max[126] == 0xccu8);
    assert(!open_completion_challenge_rule(nfd_max));
    assert(open_completion_challenge_rule(Seq::new(16, |_: int| b'Z')));
    assert(open_completion_challenge_rule(Seq::new(16, |_: int| b'a')));
    assert(open_completion_challenge_rule(Seq::new(16, |_: int| b'z')));
    assert(open_completion_challenge_rule(Seq::new(16, |_: int| b'0')));
    assert(open_completion_challenge_rule(Seq::new(16, |_: int| b'-')));
    assert(open_completion_challenge_rule(Seq::new(16, |_: int| b'_')));
}

}

verus! {

pub fn check_frame_kind() {
    let request = classify_message(Some(RpcId::Int(-7i64)), Some("initialize"));
    assert(request == MessageKind::Request(RpcId::Int(-7i64), "initialize"));
    let notification = classify_message(None, Some(""));
    let response = classify_message(Some(RpcId::Int(11i64)), None);
    let incomplete = classify_message(None, None);
    assert(notification == MessageKind::Notification("")); // checks message_kind_rule as message-kind with check_frame_kind in decoded_frame_kind_preserves_the_id_and_method
    assert(response == MessageKind::Response(RpcId::Int(11i64)));
    assert(incomplete == MessageKind::MissingIdAndMethod);
}

}

verus! {

pub fn check_prompt_routing() {
    let result = route_prompt_frame(true, false, Some(false), false, true);
    assert(result == PromptRoute::Forward); // checks prompt_route_rule as prompt-route with check_prompt_routing in prompt_buffer_routing_and_limits
    let exact = route_prompt_frame(false, true, Some(true), false, true);
    let other = route_prompt_frame(false, true, Some(false), true, false);
    let early = route_prompt_frame(false, true, None, true, false);
    let lost = route_prompt_frame(false, true, None, true, true);
    assert(exact == PromptRoute::Forward && other == PromptRoute::Drop);
    assert(early == PromptRoute::Buffer && lost == PromptRoute::Drop);
}

pub fn check_prompt_buffer_size() {
    let last = buffered_frame_fits(127, 1048575, 1);
    assert(last); // checks buffered_frame_rule as buffered-frame with check_prompt_buffer_size in prompt_buffer_routing_and_limits
    let too_many = buffered_frame_fits(128, 0, 1);
    let too_large = buffered_frame_fits(127, 1048575, 2);
    let exact_limit = buffered_frame_fits(0, 1048576, 0);
    assert(!too_many && !too_large && exact_limit);
}

pub fn prompt_buffer_owns_the_bound() {
    let empty = cma_codex_acp::PromptBufferBytes::empty();
    assert(cma_codex_acp::buffer_bytes(&empty) == 0); // checks empty_prompt_buffer_rule as prompt-buffer-empty with prompt_buffer_owns_the_bound in prompt_buffer_routing_and_limits
    let full = empty.admit_frame(0, 1048576);
    assert(full.is_some() && cma_codex_acp::buffer_bytes(&full->Some_0) == 1048576); // checks buffer_admission_rule as prompt-buffer-admission with prompt_buffer_owns_the_bound in prompt_buffer_routing_and_limits
    if let Some(full) = full {
        let refused = full.admit_frame(1, 1);
        assert(refused.is_none());
    }
}

}

verus! {

pub fn check_permission_selection() {
    proof {
        reveal_strlit("approved");
        reveal_strlit("approved_for_session");
        reveal_strlit("denied");
        reveal_strlit("abort");
        reveal_strlit(" Approved ");
        reveal_strlit("accept");
        reveal_strlit("acceptForSession");
        reveal_strlit("decline");
        reveal_strlit("cancel");
        reveal_strlit("");
    }
    let once = cma_codex_acp::translate_permission_selection(true, Some("approved"));
    assert(once@ == "accept"@); // checks permission_selection_rule as permission-selection with check_permission_selection in permission_selections_keep_exact_native_decisions
    let session = cma_codex_acp::translate_permission_selection(true, Some("approved_for_session"));
    let denied = cma_codex_acp::translate_permission_selection(true, Some("denied"));
    let cancelled = cma_codex_acp::translate_permission_selection(false, Some("approved"));
    let unrecognized = cma_codex_acp::translate_permission_selection(true, Some(" Approved "));
    let missing = cma_codex_acp::translate_permission_selection(true, None);
    assert(session@ == "acceptForSession"@ && denied@ == "decline"@);
    assert(cancelled@ == "cancel"@ && unrecognized@ == "cancel"@ && missing@ == "cancel"@);
}

}

verus! {

pub fn check_observed_permission() {
    proof! { reveal_strlit("selected"); reveal_strlit("Selected"); reveal_strlit("approved"); reveal_strlit("accept"); reveal_strlit("cancel"); reveal_strlit("abort"); reveal_strlit("denied"); reveal_strlit("approved_for_session"); reveal_strlit("decline"); reveal_strlit("acceptForSession"); }
    let exact = cma_codex_acp::translate_observed_permission(Some("selected"), Some("approved"));
    let wrong = cma_codex_acp::translate_observed_permission(Some("Selected"), Some("approved"));
    assert(exact@ == "accept"@ && wrong@ == "cancel"@); // checks observed_permission_rule as observed-permission with check_observed_permission in observed_prompt_and_permission_are_bound_to_exact_native_text
}

pub fn check_native_open_effects(thread: &str) {
    let ready = cma_codex_acp::native_open_effects(Some(thread), true, false);
    let closed = cma_codex_acp::native_open_effects(Some(thread), true, true);
    let absent = cma_codex_acp::native_open_effects(None, false, false);
    assert(ready.remove_thread == Some(thread) && ready.alive && !closed.alive && absent.remove_thread is None && !absent.alive); // checks native_open_effects_rule as native-open-effects with check_native_open_effects in open_effects_bind_removal_liveness_and_count
}

pub fn check_open_record_filter() {
    proof! { reveal_strlit("a"); reveal_strlit("b"); }
    let other = cma_codex_acp::keep_open_record("a", "b");
    let exact = cma_codex_acp::keep_open_record("a", "a");
    assert(other && !exact); // checks keep_open_record_rule as open-record-filter with check_open_record_filter in open_effects_bind_removal_liveness_and_count
}

pub fn check_native_open_count() {
    let first = cma_codex_acp::counted_native_open(0);
    let duplicate = cma_codex_acp::counted_native_open(1);
    let cap = cma_codex_acp::counted_native_open(usize::MAX);
    assert(first == 1 && duplicate == 2 && cap == usize::MAX); // checks native_open_count_rule as native-open-count with check_native_open_count in open_effects_bind_removal_liveness_and_count
}

pub fn check_session_load_plan() {
    let startup = cma_codex_acp::plan_session_load(cma_codex_acp::OpenKind::Resume, Some(true));
    let load = cma_codex_acp::plan_session_load(cma_codex_acp::OpenKind::Load, None);
    assert(!startup.fetch_models && !startup.defer_metadata && !startup.publish_history && load.fetch_models && load.defer_metadata && load.publish_history); // checks session_load_plan_rule as session-load-plan with check_session_load_plan in load_effects_select_native_history_provider_and_title
}

pub fn check_opened_thread() {
    let history = cma_codex_acp::select_opened_thread(Some(1u32), Some(2u32));
    let resume = cma_codex_acp::select_opened_thread(None, Some(2u32));
    assert(history == Some(1u32) && resume == Some(2u32)); // checks opened_thread_rule as opened-thread with check_opened_thread in load_effects_select_native_history_provider_and_title
}

pub fn check_configured_provider() {
    proof! { reveal_strlit(""); reveal_strlit("a"); }
    let name = cma_codex_acp::configured_provider(Some("a"));
    let empty = cma_codex_acp::configured_provider(Some(""));
    assert((name matches Some(provider) && provider@ == "a"@) && empty is None); // checks configured_provider_rule as configured-provider with check_configured_provider in load_effects_select_native_history_provider_and_title
}

pub fn check_session_title() {
    proof! { reveal_strlit(""); reveal_strlit("a"); reveal_strlit("New Agent"); }
    let accepted = cma_codex_acp::has_session_title(Some("a"));
    let default = cma_codex_acp::has_session_title(Some("New Agent"));
    let empty = cma_codex_acp::has_session_title(Some(""));
    assert(accepted && !default && !empty); // checks session_title_rule as session-title with check_session_title in load_effects_select_native_history_provider_and_title
}

pub fn check_observed_prompt() {
    proof! { reveal_strlit("warning"); }
    let methods: &[&str] = &["warning"];
    assert(exists |i: int| 0 <= i < methods@.len() && (#[trigger] methods@[i])@ == "warning"@);
    let warning = cma_codex_acp::route_observed_prompt("warning", methods, None, None, None, false, true);
    let missing = cma_codex_acp::route_observed_prompt("warning", methods, None, Some("t"), None, true, false);
    let matched = cma_codex_acp::route_observed_prompt("warning", methods, Some("s"), Some("t"), Some(("s", "t")), false, true);
    assert(warning is Forward && missing is Drop && matched is Forward); // checks observed_prompt_route_rule as observed-prompt-route with check_observed_prompt in observed_prompt_and_permission_are_bound_to_exact_native_text
}

pub fn check_prompt_frame_size() {
    let full = cma_codex_acp::prompt_frame_size(Some(7), 2);
    let missing = cma_codex_acp::prompt_frame_size(None, 2);
    assert(full == 9 && missing == 2); // checks prompt_frame_size_rule as prompt-frame-size with check_prompt_frame_size in observed_prompt_and_permission_are_bound_to_exact_native_text
}

pub fn check_prompt_push() {
    let start = cma_codex_acp::BufferedPrompt {
        frames: Vec::<u32>::new(), bytes: cma_codex_acp::PromptBufferBytes::empty(), overflowed: false,
    };
    let full = cma_codex_acp::push_prompt_frame(start, 1_048_576, 1);
    let ghost exact = full.frames@ =~= seq![1u32] && !full.overflowed;
    let overflow = cma_codex_acp::push_prompt_frame(full, 1, 2);
    assert(exact && overflow.frames@.len() == 0 && overflow.overflowed); // checks prompt_push_rule as prompt-push with check_prompt_push in observed_prompt_and_permission_are_bound_to_exact_native_text
}

}
