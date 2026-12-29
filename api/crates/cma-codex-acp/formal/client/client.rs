use cma_codex_acp::{
    buffered_frame_fits, classify_message, is_valid_open_completion_challenge,
    open_completion_challenge_rule, route_prompt_frame, rpc_id_text_rule, MessageKind, PromptRoute, RpcId,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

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
    let saturated = buffered_frame_fits(0, usize::MAX, 0);
    assert(!too_many && !too_large && saturated);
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
