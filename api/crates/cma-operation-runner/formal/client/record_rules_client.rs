use cma_operation_runner::agent_ownership::record_rules::{
    member_instance_valid, member_relay_valid, owner_fence_epoch, receiver_diagnostics_mode,
    stored_owner_identity, ReceiverDiagnosticsMode, ReceiverDiagnosticsSetting,
    MemberRelay, OwnerFenceRefusal, OwnerRecordRefusal,
};

verus! {

pub fn check_stored_owner_identity() {
    proof { reveal_strlit("member"); }
    let malformed = stored_owner_identity("", 0, 2);
    assert(malformed == Err(OwnerRecordRefusal::InvalidIdentity)); // checks stored_owner_identity_result with check_stored_owner_identity in record_cases::owner_read_preserves_refusal_priority
    let incompatible = stored_owner_identity("member", 1, 2);
    assert(incompatible == Err(OwnerRecordRefusal::IncompatibleProtocol));
    let accepted = stored_owner_identity("member", 1, PROTOCOL_VERSION);
    assert(accepted is Ok);
}

pub fn check_signed_owner_fence(protocol: u32, epoch: u64) {
    let incompatible = owner_fence_epoch(2, 0);
    assert(incompatible == Err(OwnerFenceRefusal::IncompatibleProtocol)); // checks owner_fence_epoch_result with check_signed_owner_fence in record_cases::owner_filter_preserves_signed_epoch_and_refusal_priority
    let too_large = owner_fence_epoch(PROTOCOL_VERSION, i64::MAX as u64 + 1);
    assert(too_large == Err(OwnerFenceRefusal::EpochOutOfRange));
    let limit = owner_fence_epoch(PROTOCOL_VERSION, i64::MAX as u64);
    assert(limit == Ok(i64::MAX));
    let exact = owner_fence_epoch(protocol, epoch);
    assert(exact matches Ok(signed) ==> 0 < signed && signed as int == epoch as int);
}

pub fn check_receiver_diagnostics_setting(setting: ReceiverDiagnosticsSetting<'_>) {
    let absent = receiver_diagnostics_mode(ReceiverDiagnosticsSetting::Absent);
    assert(absent == ReceiverDiagnosticsMode::Disabled); // checks receiver_diagnostics_setting_result with check_receiver_diagnostics_setting in record_cases::receiver_diagnostics_requires_explicit_boolean_text
    let mode = receiver_diagnostics_mode(setting);
    assert((mode is Enabled) <==> (setting matches ReceiverDiagnosticsSetting::Text(text) && text@ == "true"@));
    let invalid = receiver_diagnostics_mode(ReceiverDiagnosticsSetting::NonUnicode);
    assert(invalid == ReceiverDiagnosticsMode::Invalid);
    let explicit = receiver_diagnostics_mode(ReceiverDiagnosticsSetting::Text("true"));
    assert(explicit == ReceiverDiagnosticsMode::Enabled);
}

pub fn check_member_instance() {
    let limit = member_instance_valid(&[b'a'; 128]);
    assert(limit); // checks member_instance_result with check_member_instance in record_cases::member_record_validates_the_exact_instance_and_relay
    let long = member_instance_valid(&[b'a'; 129]);
    assert(!long);
    let empty = member_instance_valid(&[]);
    assert(!empty);
}

pub fn check_member_relay() {
    proof { reveal_strlit("https"); reveal_strlit(""); reveal_strlit("/"); }
    let relay = MemberRelay {
        address_bytes: 2_048, scheme: "https", has_host: true, username: "",
        has_password: false, has_query: false, has_fragment: false, path: "/",
    };
    let root = member_relay_valid(relay, 1);
    assert(root); // checks member_relay_result with check_member_relay in record_cases::member_record_validates_the_exact_instance_and_relay
    let full = member_relay_valid(relay, 0);
    assert(!full);
    let query = member_relay_valid(MemberRelay { has_query: true, ..relay }, 1);
    assert(!query);
}

}
