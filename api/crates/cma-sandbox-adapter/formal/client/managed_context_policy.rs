use cma_runtime_wire::wire::WireOperation;
use cma_sandbox_contract::error::AdapterError;
use cma_sandbox_contract::ingress_budget::{admitted_error::AdmittedError, AdmissionRefusal};
use cma_sandbox_adapter::hosted_managed_context_policy::*;
use vstd::prelude::*;

verus! {

pub fn source_owner(observed: Option<ContextSourceOwner>) {
    let exact = context_source_owned(observed);
    let missing = context_source_owned(None);
    let valid = context_source_owned(Some(ContextSourceOwner { source: true, binding: Some(true) }));
    let foreign = context_source_owned(Some(ContextSourceOwner { source: false, binding: Some(true) }));
    let foreign_binding = context_source_owned(Some(ContextSourceOwner { source: true, binding: Some(false) }));
    let ghost expected = match observed { None => true, Some(owner) => owner.source && owner.binding == Some(true) };
    assert(exact == expected && missing && valid && !foreign && !foreign_binding); // checks context_source_owner_rule with managed_context_policy::source_owner in managed_context_policy::context_binding_requires_every_present_source_and_binding
}

pub fn binding_owner(root: bool, backend: Option<bool>, access: Option<ContextSourceOwner>, provider: Option<ContextSourceOwner>) {
    let exact = context_binding_owned(root, backend, access, provider);
    let accepted = context_binding_owned(true, Some(true), None, None);
    let wrong_root = context_binding_owned(false, Some(true), None, None);
    let wrong_backend = context_binding_owned(true, Some(false), None, None);
    let wrong_access = context_binding_owned(true, Some(true), Some(ContextSourceOwner { source: false, binding: None }), None);
    let wrong_provider = context_binding_owned(true, Some(true), None, Some(ContextSourceOwner { source: true, binding: Some(false) }));
    let ghost all_access = match access { None => true, Some(o) => o.source && o.binding == Some(true) };
    let ghost all_provider = match provider { None => true, Some(o) => o.source && o.binding == Some(true) };
    assert(exact == (root && backend == Some(true) && all_access && all_provider) && accepted && !wrong_root && !wrong_backend && !wrong_access && !wrong_provider); // checks context_binding_owner_rule with managed_context_policy::binding_owner in managed_context_policy::context_binding_requires_every_present_source_and_binding
}

pub fn status(identity: bool, filesystem: bool, credential: bool, restoring: bool) {
    let actual = managed_status_ready(identity, filesystem, credential, restoring);
    let ready = managed_status_ready(true, true, true, false);
    let no_files = managed_status_ready(true, false, true, false);
    let no_key = managed_status_ready(true, true, false, false);
    let pending = managed_status_ready(true, true, true, true);
    let wrong_identity = managed_status_ready(false, true, true, false);
    assert(actual == (identity && filesystem && credential && !restoring) && ready && !no_files && !no_key && !pending && !wrong_identity); // checks managed_status_ready_rule with managed_context_policy::status in managed_context_policy::managed_status_receipt_and_write_are_exact
}

pub fn receipt(sequence: u64, matches: Option<bool>) {
    let actual = managed_receipt_gate(sequence, matches);
    let zero = managed_receipt_gate(0, Some(true));
    let missing = managed_receipt_gate(1, None);
    let other = managed_receipt_gate(1, Some(false));
    let exact = managed_receipt_gate(1, Some(true));
    assert(actual == (sequence > 0 && matches == Some(true)) && !zero && !missing && !other && exact); // checks managed_receipt_gate_rule with managed_context_policy::receipt in managed_context_policy::managed_status_receipt_and_write_are_exact
}

pub fn write_receipt(path: bool, digest: Option<bool>, bytes: Option<bool>) {
    let actual = managed_instruction_write_matches(path, digest, bytes);
    let wrong_path = managed_instruction_write_matches(false, Some(true), Some(true));
    let wrong_digest = managed_instruction_write_matches(true, Some(false), Some(true));
    let wrong_size = managed_instruction_write_matches(true, Some(true), Some(false));
    let valid = managed_instruction_write_matches(true, Some(true), Some(true));
    assert(actual == (path && digest == Some(true) && bytes == Some(true)) && valid && !wrong_path && !wrong_digest && !wrong_size); // checks managed_instruction_write_rule with managed_context_policy::write_receipt in managed_context_policy::managed_status_receipt_and_write_are_exact
}

pub fn guidance_bytes(bytes: &[u8]) {
    let actual = managed_guidance_allowed(bytes);
    let valid = managed_guidance_allowed(&[1,2]);
    let late_null = managed_guidance_allowed(&[1,0]);
    let empty = managed_guidance_allowed(&[]);
    assert(actual == (0 < bytes@.len() <= 16*1024 && forall |i: int| 0 <= i < bytes@.len() ==> bytes@[i] != 0) && valid && !late_null && !empty); // checks managed_guidance_bytes_rule with managed_context_policy::guidance_bytes in managed_context_policy::guidance_checks_original_bytes_and_complete_history
}

pub fn guidance_history(count: usize, rows: &[&[u8]]) {
    let actual = managed_guidance_history_allowed(count, rows);
    let good: &[u8] = &[1,2];
    let bad: &[u8] = &[1,0];
    let valid = managed_guidance_history_allowed(2, &[good,good]);
    let unsafe_second = managed_guidance_history_allowed(2, &[good,bad]);
    let empty = managed_guidance_history_allowed(0, &[]);
    let missing = managed_guidance_history_allowed(3, &[good,good]);
    assert(actual == (rows@.len() == count <= 8 && forall |i: int| 0 <= i < rows@.len() ==> guidance_bytes_allowed(#[trigger] rows@[i]@)) && valid && !unsafe_second && empty && !missing); // checks managed_guidance_history_rule with managed_context_policy::guidance_history in managed_context_policy::guidance_checks_original_bytes_and_complete_history
}

pub fn guidance_size(guidance: usize, owner: usize) {
    let actual = managed_guidance_size(guidance, owner);
    let exact = managed_guidance_size(16384, 16382);
    let excess = managed_guidance_size(16384, 16383);
    let empty = managed_guidance_size(16384, 0);
    let overflow = managed_guidance_size(usize::MAX, 1);
    let ghost total = guidance as int + owner as int + if owner == 0 { 0int } else { 2int };
    assert((match actual { Some(bytes) => total <= 32768 && bytes == total, None => total > 32768 }) && exact == Some(32768) && excess == None && empty == Some(16384) && overflow == None); // checks managed_guidance_size_rule with managed_context_policy::guidance_size in managed_context_policy::guidance_size_preserves_separator_and_exact_limit
}

pub fn prefix_offset(original: &[u8], prefix: &[u8]) {
    let actual = managed_prefix_offset(original, prefix);
    let direct = managed_prefix_offset(&[b'a'], &[b'a']);
    let separated = managed_prefix_offset(&[b'a',b'\n',b'\n',b'x'], &[b'a']);
    let glued = managed_prefix_offset(&[b'a',b'x'], &[b'a']);
    let foreign = managed_prefix_offset(&[b'a',b'b'], &[b'a',b'c']);
    let ghost matches_prefix = prefix@.len() <= original@.len() && forall |i: int| 0 <= i < prefix@.len() ==> prefix@[i] == original@[i];
    let ghost complete = original@.len() == prefix@.len();
    let ghost delimiter = original@.len() >= prefix@.len() + 2
        && original@[prefix@.len() as int] == b'\n' && original@[prefix@.len() as int + 1] == b'\n';
    assert((match actual { Some(offset) => matches_prefix && ((complete && offset == prefix@.len()) || (delimiter && offset == prefix@.len() + 2)), None => !matches_prefix || !complete && !delimiter }) && direct == Some(1) && separated == Some(3) && glued is None && foreign is None); // checks managed_prefix_offset_rule with managed_context_policy::prefix_offset in managed_context_policy::prefix_matching_requires_exact_bytes_and_separator
}

pub fn prefix_selection(rows: &[Option<usize>]) {
    let actual = managed_prefix_selection(rows);
    let longest = managed_prefix_selection(&[Some(1),None,Some(3)]);
    let tied = managed_prefix_selection(&[Some(3),Some(1),Some(3)]);
    let missing = managed_prefix_selection(&[None,None]);
    assert((match actual { // checks managed_prefix_selection_rule with managed_context_policy::prefix_selection in managed_context_policy::prefix_selection_checks_complete_roster_and_last_tie
        None => forall |i: int| 0 <= i < rows@.len() ==> rows@[i] is None,
        Some(index) => index < rows@.len() && rows@[index as int] is Some && forall |i: int| 0 <= i < rows@.len() && rows@[i] is Some ==> rows@[i]->Some_0 < rows@[index as int]->Some_0 || rows@[i]->Some_0 == rows@[index as int]->Some_0 && i <= index,
    }) && longest == Some(2) && tied == Some(2) && missing is None);
}

pub fn goal_receipt(fields: Option<usize>, version: bool, reported: Option<&str>, expected: &str, absent: bool) {
    let actual = managed_goal_receipt_matches(fields, version, reported, expected, absent);
    let accepted = managed_goal_receipt_matches(Some(3), true, Some("s"), "s", true);
    let extra = managed_goal_receipt_matches(Some(4), true, Some("s"), "s", true);
    let wrong_version = managed_goal_receipt_matches(Some(3), false, Some("s"), "s", true);
    let missing_goal = managed_goal_receipt_matches(Some(3), true, Some("s"), "s", false);
    proof { reveal_strlit("s"); reveal_strlit("other"); assert("s"@.len() == 1); assert("other"@.len() == 5); }
    let foreign = managed_goal_receipt_matches(Some(3), true, Some("other"), "s", true);
    assert(actual == (fields == Some(3) && version && (reported matches Some(session) && session@ == expected@) && absent) && accepted && !extra && !wrong_version && !missing_goal && !foreign); // checks managed_goal_receipt_rule with managed_context_policy::goal_receipt in managed_context_policy::goal_probe_requires_exact_response_and_unchanged_runtime
}

pub fn goal_stable(receipt: bool, status: Option<bool>) {
    let actual = managed_goal_stable(receipt, status);
    let accepted = managed_goal_stable(true,Some(true));
    let missing = managed_goal_stable(true,None);
    let moved = managed_goal_stable(true,Some(false));
    let invalid = managed_goal_stable(false,Some(true));
    assert(actual == (receipt && status == Some(true)) && accepted && !missing && !moved && !invalid); // checks managed_goal_stable_rule with managed_context_policy::goal_stable in managed_context_policy::goal_probe_requires_exact_response_and_unchanged_runtime
}

pub fn tool_authority(access: bool, provider: bool, installed: Option<ContextToolAuthority>) {
    use ContextToolAuthority::*;
    let actual = context_tool_authority(access, provider, installed);
    let access_new = context_tool_authority(true,false,None);
    let provider_new = context_tool_authority(false,true,None);
    let access_existing = context_tool_authority(true,false,Some(Access));
    let provider_existing = context_tool_authority(false,true,Some(Provider));
    let foreign = context_tool_authority(true,false,Some(Provider));
    let ambiguous = context_tool_authority(true,true,None);
    let missing = context_tool_authority(false,false,None);
    let ghost expected = if access && !provider && (installed is None || installed == Some(Access)) { Some(Access) }
        else if provider && !access && (installed is None || installed == Some(Provider)) { Some(Provider) } else { None };
    assert(actual == expected && access_new == Some(Access) && provider_new == Some(Provider) && access_existing == Some(Access) && provider_existing == Some(Provider) && foreign is None && ambiguous is None && missing is None); // checks context_tool_authority_rule with managed_context_policy::tool_authority in managed_context_policy::tool_authority_requires_the_unique_matching_source
}

pub fn unique_tool(rows: &[bool]) {
    let result = managed_unique_tool(rows);
    let unique = managed_unique_tool(&[false,true,false]);
    let later = managed_unique_tool(&[true,false,true]);
    let empty = managed_unique_tool(&[false,false]);
    assert((match result { // checks managed_unique_tool_rule with managed_context_policy::unique_tool in managed_context_policy::tool_selection_requires_exactly_one_observed_descriptor
        Some(index) => index < rows@.len() && rows@[index as int] && forall |i: int| 0 <= i < rows@.len() && i != index ==> !rows@[i],
        None => (forall |i: int| 0 <= i < rows@.len() ==> !rows@[i])
            || exists |i: int, j: int| 0 <= i < j < rows@.len() && rows@[i] && rows@[j],
    }) && unique == Some(1) && later is None && empty is None);
}


pub fn goal_identity_bytes(strict: bool, sandbox: usize, home: usize) {
    let actual = managed_goal_identity_bytes(strict, sandbox, home);
    let admitted = managed_goal_identity_bytes(true, 7, 5);
    let excessive = managed_goal_identity_bytes(true, usize::MAX, 1);
    let soft = managed_goal_identity_bytes(false, usize::MAX, 1);
    let ghost sum = sandbox as int + home as int;
    let ghost matches_original = (!strict && actual == Some(0)
        || strict && ((sum <= usize::MAX as int && actual matches Some(bytes) && bytes == sum)
            || (sum > usize::MAX as int && actual is None)))
        && admitted == Some(12) && excessive is None && soft == Some(0);
    assert(matches_original); // checks managed_goal_identity_bytes_rule with managed_context_policy::goal_identity_bytes in managed_context_policy::strict_goal_reserves_only_the_two_original_identity_fields
}

pub fn goal_decode_error(strict: bool, error: AdmittedError<u64>) {
    let ghost old_error = error;
    let observed = managed_goal_decode_error(strict, error);
    let malformed = AdmissionRefusal::InvalidPlan { phase: "admitted source JSON" };
    let strict_malformed = managed_goal_decode_error(true, AdmittedError::<u64>::Refused(malformed));
    let soft_malformed = managed_goal_decode_error(false, AdmittedError::<u64>::Refused(malformed));
    let original = managed_goal_decode_error(true, AdmittedError::Adapter(9u64));
    let ghost wrong_shape = old_error matches
        AdmittedError::Refused(AdmissionRefusal::InvalidPlan { phase })
        && phase@ == "admitted source JSON"@;
    let ghost matches_original = (if strict && wrong_shape {
        observed matches AdmittedError::Unsupported(message)
            && message@ == "retained native goal state does not permit transport refresh"@
    } else {
        observed == old_error
    }) && (strict_malformed matches AdmittedError::Unsupported(message)
        && message@ == "retained native goal state does not permit transport refresh"@)
        && soft_malformed == AdmittedError::Refused(malformed) && original == AdmittedError::Adapter(9u64);
    assert(matches_original); // checks managed_goal_decode_error_rule with managed_context_policy::goal_decode_error in managed_context_policy::only_strict_malformed_source_is_remapped
}


pub fn instruction_reply(expected: WireOperation, observed: InstructionReplyObservation) {
    let actual = instruction_reply_route(expected, observed);
    let valid = instruction_reply_route(WireOperation::ReadAgentFile,
        InstructionReplyObservation::Frame(Some(WireOperation::ReadAgentFile)));
    let same_failure = instruction_reply_route(WireOperation::ReadAgentFile,
        InstructionReplyObservation::Failure(WireOperation::ReadAgentFile));
    let other_failure = instruction_reply_route(WireOperation::ReadAgentFile,
        InstructionReplyObservation::Failure(WireOperation::WriteAgentFile));
    let absent = instruction_reply_route(WireOperation::ReadAgentFile,
        InstructionReplyObservation::Frame(None));
    let ghost original = match observed {
        InstructionReplyObservation::Failure(operation) =>
            if operation == expected { actual is Failure } else { actual is Unexpected },
        InstructionReplyObservation::Frame(operation) =>
            if operation == Some(expected) { actual is Continue } else { actual is Unexpected },
    };
    assert(original && valid is Continue && same_failure is Failure && other_failure is Unexpected && absent is Unexpected); // checks instruction_reply_route_rule with managed_context_policy::instruction_reply in managed_context_policy::instruction_reply_accepts_only_the_requested_operation
}

pub fn instruction_decode(encoded: usize) {
    let actual = instruction_decode_capacity(encoded);
    let empty = instruction_decode_capacity(0);
    let partial = instruction_decode_capacity(1);
    let quartet = instruction_decode_capacity(4);
    let next = instruction_decode_capacity(5);
    let ghost bytes = encoded as int;
    let ghost groups = bytes / 4 + if bytes % 4 == 0 { 0int } else { 1int };
    assert(actual as int == groups * 3 && empty == 0 && partial == 3 && quartet == 3 && next == 6); // checks instruction_decode_capacity_rule with managed_context_policy::instruction_decode in managed_context_policy::instruction_decode_capacity_counts_complete_and_partial_quartets
}


pub fn context_transport(explicit: Option<u64>, installed: Option<u64>) {
    let actual = context_transport_selection(explicit, installed);
    let chosen = context_transport_selection(Some(7u64), Some(9u64));
    let fallback = context_transport_selection(None, Some(9u64));
    let absent = context_transport_selection(None::<u64>, None);
    assert((match explicit { Some(value) => actual == Some(value), None => actual == installed }) && chosen == Some(7u64) && fallback == Some(9u64) && absent is None); // checks context_transport_selection_rule with managed_context_policy::context_transport in managed_context_policy::explicit_tool_transport_precedes_installed
}

pub fn tool_refusal(observed: Option<&AdapterError>) {
    let actual = context_tool_refusal(observed);
    let absent = context_tool_refusal(None);
    let revoked_error = AdapterError::AccessRevoked;
    let revoked = context_tool_refusal(Some(&revoked_error));
    let ghost original = match observed {
        Some(AdapterError::Rejected(_)) => actual matches Some(reason)
            && reason@ == "retained tool transport authority refused maintenance"@,
        _ => actual is None,
    };
    assert(original && absent is None && revoked is None); // checks context_tool_refusal_rule with managed_context_policy::tool_refusal in managed_context_policy::only_rejected_tool_errors_change_category
}


pub fn receipt_identity(sequence: u64, observed: Option<&str>, supplied: &str) {
    let selected = managed_receipt_identity(sequence, observed, supplied);
    let valid = managed_receipt_identity(1, Some("exact"), "exact");
    let wrong = managed_receipt_identity(1, Some("actual"), "different");
    let missing = managed_receipt_identity(1, None, "exact");
    let zero = managed_receipt_identity(0, Some("exact"), "exact");
    assert(selected == (sequence != 0 && observed is Some && observed->Some_0@ == supplied@) && valid && !wrong && !missing && !zero); // checks managed_receipt_identity_rule with managed_context_policy::receipt_identity in hosted::live::managed_context::writer_tests::readiness_receipt_checks_original_bytes_and_zero_sequence
}

}
