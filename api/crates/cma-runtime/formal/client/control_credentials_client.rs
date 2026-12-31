use cma_runtime::control_credentials::*;
use cma_runtime::decisions::Phase;
use cma_runtime::enforcement::{lower_hex_digit, lowercase_hex, same_bytes};
use vstd::prelude::*;

verus! {

pub fn check_control_token_format(bytes: &[u8], wrong: &[u8])
    requires bytes@.len() == 64,
        forall|i: int| 0 <= i < 64 ==> #[trigger] bytes@[i] == b'a',
        wrong@.len() == 64,
        wrong@[0] == b'A',
{
    let valid = control_token_valid(bytes);
    let missing = control_token_valid(&[]);
    let uppercase = control_token_valid(wrong);
    proof! {
        assert forall|i: int| 0 <= i < 64 implies lower_hex_digit(#[trigger] bytes@[i]) by {
            assert(bytes@[i] == b'a');
        }
        assert(lowercase_hex(bytes@, 64));
        assert(!lowercase_hex(wrong@, 64)) by {
            if lowercase_hex(wrong@, 64) {
                assert(lower_hex_digit(wrong@[0]));
            }
        }
    }
    assert(valid && !missing && !uppercase); // checks control_token_format_rule with control_credentials_client::check_control_token_format in control_credentials::control_token_format_is_exact
}

pub fn check_control_path(path: &[u8]) {
    let allowed = control_request_exempt(path);
    let live = b"/livez".as_slice();
    let ready = b"/ready".as_slice();
    let readyz = b"/readyz".as_slice();
    let exact_ready = control_request_exempt(readyz);
    let not_ready = control_request_exempt(&[]);
    proof! {
        assert(readyz@ =~= b"/readyz"@);
        assert(same_bytes(readyz@, b"/readyz"@));
        assert(live@ =~= b"/livez"@);
        assert(ready@ =~= b"/ready"@);
        assert(live@.len() == 6);
        assert(ready@.len() == 6);
        assert(readyz@.len() == 7);
    }
    assert(exact_ready && !not_ready); // checks control_exempt_path_rule with control_credentials_client::check_control_path in control_credentials::health_paths_are_exact
    assert(allowed ==> same_bytes(path@, b"/livez"@)
        || same_bytes(path@, b"/ready"@) || same_bytes(path@, b"/readyz"@));
}

pub fn check_single_control_token(first: Option<&[u8]>, repeated: bool) {
    let selected = single_control_token(first, repeated);
    let unique = single_control_token(Some(b"one"), false);
    let duplicate = single_control_token(Some(b"one"), true);
    let missing = single_control_token(None, false);
    assert((selected is Some ==> selected == first) && unique is Some && duplicate is None && missing is None); // checks single_control_token_rule with control_credentials_client::check_single_control_token in control_credentials::one_header_returns_original_value
}

pub fn check_runtime_credential_phase(phase: Phase) {
    let allowed = runtime_credential_installed(phase);
    let started = runtime_credential_installed(Phase::Credentialed);
    let installed = runtime_credential_installed(Phase::Installed);
    let provisioned = runtime_credential_installed(Phase::Provisioned);
    assert(started && !installed && !provisioned && (allowed ==> phase is Credentialed)); // checks runtime_credential_phase_rule with control_credentials_client::check_runtime_credential_phase in control_credentials::runtime_credential_requires_completed_delivery
}

pub fn check_unowned_preparation_phase(observed: Option<Phase>) {
    let allowed = runtime_unowned_preparation(observed);
    let installed = runtime_unowned_preparation(Some(Phase::Installed));
    let provisioned = runtime_unowned_preparation(Some(Phase::Provisioned));
    let absent = runtime_unowned_preparation(None);
    assert(installed && !provisioned && !absent && (allowed ==> observed == Some(Phase::Installed))); // checks unowned_preparation_phase_rule with control_credentials_client::check_unowned_preparation_phase in control_credentials::unowned_preparation_requires_observed_installation
}

pub fn check_runtime_preparation_gate(request: PreparationRequest) {
    let gate = runtime_preparation_gate(request);
    let observation = runtime_preparation_gate(PreparationRequest::Resources);
    let archive = runtime_preparation_gate(PreparationRequest::CacheSkillArchive);
    let ordinary = runtime_preparation_gate(PreparationRequest::Other);
    assert(observation is Observation && archive is Preparation && ordinary is Credentialed && ((gate is Observation) <==> (request is Resources)) && ((gate is Preparation) <==> (request is CacheSkillArchive))); // checks runtime_preparation_gate_rule with control_credentials_client::check_runtime_preparation_gate in control_credentials::preparation_gate_is_limited_to_the_original_request_tags
}

}
