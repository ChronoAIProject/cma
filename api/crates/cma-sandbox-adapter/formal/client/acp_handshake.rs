use cma_sandbox_adapter::acp_handshake_rules::{
    attach_settings, confirmed_mode, device_authentication_at, device_authentication_id, loaded_for_settings, missing_mode_session, mode_recovery,
    mode_repair_inputs, CurrentOpen, Greeting, ModeConfirmation, ModeError, SessionAttachment,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

fn pinned_context_never_runs_settings_early<Hello>(hello: Hello) {
    let fresh = attach_settings(false, &Greeting::Fresh(hello), Some(3));
    let pinned = attach_settings(true, &Greeting::<Hello>::Existing, Some(3));
    let replay = attach_settings(false, &Greeting::<Hello>::Existing, Some(3));
    let ordinary = attach_settings(false, &Greeting::<Hello>::Existing, None);
    assert((pinned is DeferPermission) && (replay is ReplayContext) && (fresh is Restore) && (ordinary is Restore)); // checks attachment_settings_rule with acp_handshake::pinned_context_never_runs_settings_early in hosted::live::acp::tests::transport_refresh_tests::closed_context_reconnect_loads_same_conversation_before_settings_and_unlocks_input
}

fn only_loaded_or_reloaded_session_gets_choices() {
    let fresh = loaded_for_settings(SessionAttachment::FreshLoad, false);
    let new = loaded_for_settings(SessionAttachment::FreshNew, false);
    let prepared = loaded_for_settings(SessionAttachment::PreparedRebind, false);
    let live = loaded_for_settings(SessionAttachment::LiveRejoin, false);
    let recovered = loaded_for_settings(SessionAttachment::LiveRejoin, true);
    assert(fresh && !new && prepared && !live && recovered); // checks attachment_loaded_rule with acp_handshake::only_loaded_or_reloaded_session_gets_choices in hosted::live::acp::tests::open_completion_tests::retained_resume::restart_retries_the_same_confirmed_mode_after_exact_session_absence
}

fn repair_requires_the_actual_error_and_protocol() {
    let allowed = mode_repair_inputs(Some(9u8), Some(&7u8));
    let no_protocol = mode_repair_inputs(None::<u8>, Some(&7u8));
    let no_error = mode_repair_inputs(Some(9u8), None::<&u8>);
    assert(allowed == Some((9u8, &7u8)) && no_protocol.is_none() && no_error.is_none()); // checks mode_repair_inputs_rule with acp_handshake::repair_requires_the_actual_error_and_protocol in hosted::live::acp::tests::open_completion_tests::retained_resume::interrupted_initialize_restores_only_the_exact_missing_idle_session_once
}

fn only_exact_missing_session_error_allows_recovery(
    expected: &str, other: &str,
)
    requires expected@ != other@,
{
    let correct = missing_mode_session(ModeError {
        error_fields: Some(3), code: Some(-32603), message: Some("Internal error"),
        data_fields: Some(1), details: Some(expected),
    }, expected);
    let wrong_session = missing_mode_session(ModeError {
        error_fields: Some(3), code: Some(-32603), message: Some("Internal error"),
        data_fields: Some(1), details: Some(other),
    }, expected);
    let extra_field = missing_mode_session(ModeError {
        error_fields: Some(3), code: Some(-32603), message: Some("Internal error"),
        data_fields: Some(2), details: Some(expected),
    }, expected);
    assert(correct && !wrong_session && !extra_field); // checks missing_mode_session_rule with acp_handshake::only_exact_missing_session_error_allows_recovery in hosted::live::acp::tests::open_completion_tests::retained_resume::interrupted_initialize_restores_only_the_exact_missing_idle_session_once
}

fn only_empty_open_allows_the_reload() {
    let empty = mode_recovery(&CurrentOpen::Empty);
    let in_flight = mode_recovery(&CurrentOpen::InFlight);
    let unproven = mode_recovery(&CurrentOpen::Unproven);
    let legacy = mode_recovery(&CurrentOpen::Legacy);
    assert((empty is AfterReload) && (in_flight is InitialReply) && (unproven is InitialReply) && (legacy is InitialReply)); // checks mode_recovery_rule with acp_handshake::only_empty_open_allows_the_reload in hosted::live::acp::tests::open_completion_tests::retained_resume::interrupted_initialize_restores_only_the_exact_missing_idle_session_once
}

fn only_acknowledged_reload_reports_loaded() {
    let initial = confirmed_mode::<u8>(ModeConfirmation::InitialReply, Ok(()));
    let reloaded = confirmed_mode::<u8>(ModeConfirmation::AfterReload, Ok(()));
    let refusal = confirmed_mode(ModeConfirmation::AfterReload, Err(7u8));
    assert(initial == Ok(false) && reloaded == Ok(true) && refusal == Err(7u8)); // checks mode_confirmation_rule with acp_handshake::only_acknowledged_reload_reports_loaded in hosted::live::acp::tests::open_completion_tests::retained_resume::restart_retries_the_same_confirmed_mode_after_exact_session_absence
}


pub fn device_authentication(id: &str) {
    let actual = device_authentication_id(id);
    let exact = device_authentication_id("device");
    let suffix = device_authentication_id("owner-device");
    let upper = device_authentication_id("DEVICE");
    let absent = device_authentication_id("devic");
    let ghost bytes = id.spec_bytes();
    proof {
        reveal_strlit("device");
        assert("device"@ =~= seq!['d', 'e', 'v', 'i', 'c', 'e']);
        assert(vstd::utf8::is_ascii_chars("device"@));
        vstd::utf8::is_ascii_chars_encode_utf8("device"@);
        assert("device".spec_bytes() =~= seq![100u8, 101, 118, 105, 99, 101]);
        reveal_strlit("owner-device");
        assert("owner-device"@ =~= seq!['o', 'w', 'n', 'e', 'r', '-', 'd', 'e', 'v', 'i', 'c', 'e']);
        assert(vstd::utf8::is_ascii_chars("owner-device"@));
        vstd::utf8::is_ascii_chars_encode_utf8("owner-device"@);
        assert("owner-device".spec_bytes() =~= seq![111u8, 119, 110, 101, 114, 45, 100, 101, 118, 105, 99, 101]);
        reveal_strlit("DEVICE");
        assert("DEVICE"@ =~= seq!['D', 'E', 'V', 'I', 'C', 'E']);
        assert(vstd::utf8::is_ascii_chars("DEVICE"@));
        vstd::utf8::is_ascii_chars_encode_utf8("DEVICE"@);
        assert("DEVICE".spec_bytes() =~= seq![68u8, 69, 86, 73, 67, 69]);
        reveal_strlit("devic");
        assert("devic"@ =~= seq!['d', 'e', 'v', 'i', 'c']);
        assert(vstd::utf8::is_ascii_chars("devic"@));
        vstd::utf8::is_ascii_chars_encode_utf8("devic"@);
        assert("devic".spec_bytes() =~= seq![100u8, 101, 118, 105, 99]);
        assert(device_authentication_at("device".spec_bytes(), 0));
        assert(exists |candidate: int| #[trigger] device_authentication_at("device".spec_bytes(), candidate));
        assert(device_authentication_at("owner-device".spec_bytes(), 6));
        assert(exists |candidate: int| #[trigger] device_authentication_at("owner-device".spec_bytes(), candidate));
        assert forall |candidate: int| !#[trigger] device_authentication_at("DEVICE".spec_bytes(), candidate) by {}
        assert forall |candidate: int| !#[trigger] device_authentication_at("devic".spec_bytes(), candidate) by {}
    }
    let ghost expected = exists |index: int| 0 <= index && index + 6 <= bytes.len()
        && #[trigger] bytes[index] == b'd' && bytes[index+1] == b'e' && bytes[index+2] == b'v'
        && bytes[index+3] == b'i' && bytes[index+4] == b'c' && bytes[index+5] == b'e';
    proof {
        let has_device = exists |index: int| #[trigger] device_authentication_at(bytes, index);
        if has_device {
            let witness = choose |index: int| #[trigger] device_authentication_at(bytes, index);
            assert(0 <= witness && witness + 6 <= bytes.len());
            assert(bytes[witness] == b'd' && bytes[witness+1] == b'e' && bytes[witness+2] == b'v'
                && bytes[witness+3] == b'i' && bytes[witness+4] == b'c' && bytes[witness+5] == b'e');
            assert(expected);
        }
        if expected {
            let witness = choose |index: int| 0 <= index && index + 6 <= bytes.len()
                && #[trigger] bytes[index] == b'd' && bytes[index+1] == b'e' && bytes[index+2] == b'v'
                && bytes[index+3] == b'i' && bytes[index+4] == b'c' && bytes[index+5] == b'e';
            assert(device_authentication_at(bytes, witness));
            assert(has_device);
        }
    }
    assert(actual == expected && exact && suffix && !upper && !absent); // checks device_authentication_id_rule with acp_handshake::device_authentication in hosted::live::acp::tests::owner_authentication_precedes_a_fresh_session
}

}
