use cma_runtime::admission::*;
use cma_runtime::decisions::*;
use cma_runtime::enforcement::*;
use cma_runtime::proxy_path::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn check_owner_admission() {
        let replay = admit_owner(Some(7), 7, true, true);
        assert(!replay); // checks owner_is_admissible as owner_admission with check_owner_admission in owner_admission_contract
        let renewed = admit_owner(Some(7), 7, true, false);
        assert(renewed);
        let replacement = admit_owner(Some(7), 8, false, true);
        assert(replacement);
    }

    pub fn check_owner_revocation() {
        let result = revoke_owner(Some(7), 7, false);
        assert(result == Revocation::RefuseConflictingOwner); // checks owner_revocation with check_owner_revocation in owner_revocation_contract
        let stale = revoke_owner(Some(7), 6, false);
        assert(stale == Revocation::IgnoreObsolete);
        let exact = revoke_owner(Some(7), 7, true);
        assert(exact == Revocation::Record);
    }

    pub fn check_fence() {
        let result = stale_fence(8, 8);
        assert(result.is_none()); // checks fence_refusal with check_fence in fence_refusal_contract
        let below = stale_fence(7, 8);
        assert(below == Some(8));
    }

    pub fn check_ledger_begin() {
        let result = begin_ledger_entry(4, true);
        assert(result == LedgerBegin::Replay); // checks begin_disposition with check_ledger_begin in ledger_begin_contract
        let no_receipt = begin_ledger_entry(4, false);
        assert(no_receipt == LedgerBegin::Invalid);
        let malformed = begin_ledger_entry(5, true);
        assert(malformed == LedgerBegin::Invalid);
        let admitted = begin_ledger_entry(0, false);
        assert(admitted == LedgerBegin::Start);
        let running = begin_ledger_entry(1, false);
        assert(running == LedgerBegin::Resume);
    }

    pub fn check_failure_window() {
        let result = restart_failure_expired(600);
        assert(result); // checks failure_window with check_failure_window in restart_window_contract
        let retained = restart_failure_expired(599);
        assert(!retained);
    }

    pub fn check_healthy_period() {
        let result = restart_healthy(60);
        assert(result); // checks healthy_period with check_healthy_period in restart_window_contract
        let early = restart_healthy(59);
        assert(!early);
    }

    pub fn check_retry_schedule() {
        let stop = restart_delay(5, 16, true);
        assert(stop.is_none()); // checks retry_schedule with check_retry_schedule in restart_delay_contract
        let last = restart_delay(4, 16, false);
        assert(last == Some(RetryDelay { wait_seconds: 16, next_seconds: 16 }));
        let renewed = restart_delay(4, 16, true);
        assert(renewed == Some(RetryDelay { wait_seconds: 1, next_seconds: 2 }));
    }

    pub fn check_component(bytes: &[u8])
        requires bytes@ == seq![46u8, 97u8],
    {
        let result = safe_component(bytes);
        assert(!result); // checks safe_component_name as component_name with check_component in path_component_contract
    }

    pub fn check_credential_request() {
        let result = credential_request(0, true, false);
        assert(result == Err(CredentialRefusal::InvalidOperation)); // checks credential_request_order with check_credential_request in credential_request_contract
        let unavailable = credential_request(256, true, false);
        assert(unavailable == Err(CredentialRefusal::GithubRouteUnavailable));
        let accepted = credential_request(256, false, false);
        assert(accepted == Ok(()));
    }

    pub fn check_credential_phase() {
        let first = credential_plan(Phase::Installed);
        assert(match first { Ok(steps) => steps@[0] == Some(CredentialStep::BindProxies) && steps@[1] == Some(CredentialStep::Deliver) && steps@[2] == Some(CredentialStep::StartProxies) && steps@[3] == Some(CredentialStep::MarkCredentialed), _ => false }); // checks credential_phase with check_credential_phase in credential_phase_contract
        let pending = credential_plan(Phase::Provisioned);
        assert(pending == Err(CredentialRefusal::InstallationPending));
        let later = credential_plan(Phase::Credentialed);
        assert(match later { Ok(steps) => steps@ == seq![Some(CredentialStep::Deliver), None, None, None], _ => false });
    }

    pub fn check_supersession() {
        let exact = supersedes_session(Some(8), Some(8), true, false);
        assert(!exact); // checks session_supersession with check_supersession in session_supersession_contract
        let revoked = supersedes_session(Some(8), Some(8), true, true);
        assert(revoked);
    }

    pub fn check_announcement() {
        let identical = advance_announcement(Some(8), 8, true, false, false);
        assert(!identical); // checks announcement_advances with check_announcement in announcement_contract
        let revoked = advance_announcement(Some(8), 8, true, false, true);
        assert(revoked);
    }

    pub fn check_origin() {
        let exact = valid_origin_fence(7, 7);
        assert(exact); // checks origin_is_valid with check_origin in origin_fence_contract
        let zero = valid_origin_fence(0, 7);
        assert(!zero);
    }

    pub fn check_relative_bytes(bytes: &[u8])
        requires bytes@ == seq![97u8, 92u8, 98u8],
    {
        let result = relative_path_bytes(bytes);
        assert(!result); // checks relative_byte_envelope with check_relative_bytes in relative_path_contract
    }

    pub fn check_recover_install_phase() {
        let unready = recover_install_phase(true, false);
        assert(unready.is_none()); // checks recovered_phase with check_recover_install_phase in recover_install_phase_contract
        let ready = recover_install_phase(true, true);
        assert(ready == Some(Phase::Installed));
        let absent = recover_install_phase(false, true);
        assert(absent == Some(Phase::Provisioned));
    }

    pub fn check_reconcile_install_phase() {
        let credentialed = reconcile_install_phase(Phase::Installed, Phase::Credentialed);
        assert(credentialed == Some(Phase::Credentialed)); // checks reconciled_phase with check_reconcile_install_phase in reconcile_install_phase_contract
        let lost = reconcile_install_phase(Phase::Provisioned, Phase::Credentialed);
        assert(lost.is_none());
    }
    pub fn check_archive_slot(bytes: &[u8])
        requires bytes@ == seq![97u8, 46u8, 98u8],
    {
        let result = archive_slot(bytes);
        assert(!result); // checks retained_alias_slot with check_archive_slot in archive_slot_contract
    }

    pub fn check_protected_path(input_0: &[u8], input_1: &[u8])
        requires input_0@ == seq![99u8, 109u8, 97u8], input_1@ == seq![99u8, 109u8, 97u8, 47u8, 46u8, 99u8, 109u8, 97u8],
    {
        let result = protected_path(input_0, input_1, true);
        assert(result); // checks protected_path_rule as protected_path with check_protected_path in protected_path_contract
    }

    pub fn check_file_identity() {
        let result = runtime_identity_matches(true, b"sb", b"sb", 7, 8);
        assert(!result); // checks file_identity_rule as file_identity with check_file_identity in file_identity_contract
    }

    pub fn check_removal_budget() {
        let result = removal_budget(1, 65);
        assert(result.is_none()); // checks removal_budget_rule as removal_budget with check_removal_budget in removal_budget_contract
    }

    pub fn check_shared_file_read() {
        let result = may_use_shared_file_read(true, false, &[], b".cma");
        assert(!result); // checks shared_file_read_rule as shared_file_read with check_shared_file_read in shared_file_read_contract
    }

    pub fn check_preserve_mode() {
        let result = preserve_mode(Some(b"true"));
        assert(result == Ok(true)); // checks preserve_mode_rule as preserve_mode with check_preserve_mode in preserve_mode_contract
    }

    pub fn check_bytes_at() {
        let result = bytes_at(b"a", b"a", 1);
        assert(!result); // checks bytes_at_rule as bytes_at with check_bytes_at in bytes_at_contract
    }

    pub fn check_response_contains() {
        let result = response_contains(b"abcd", b"");
        assert(!result); // checks response_contains_rule as response_contains with check_response_contains in response_contains_contract
    }

    pub fn check_response_release() {
        let result = response_release(7, 4, false);
        assert(result == 4); // checks response_release_rule as response_release with check_response_release in response_release_contract
    }

    pub fn check_receiver_reexecution(prior: &str, next: &str)
        requires prior.spec_bytes() == b"prior"@, next.spec_bytes() == b"next"@,
    {
        let result = allow_receiver_reexecution(true, b"bootstrap", 7, 7, (b"b", Some(prior)), (b"b", Some(next)));
        assert(!result); // checks receiver_reexecution_rule as receiver_reexecution with check_receiver_reexecution in receiver_reexecution_contract
    }

    pub fn check_receiver_boot_identity(boot: &str)
        requires boot.spec_bytes() == b"current"@,
    {
        let result = allow_receiver_reexecution(true, b"bootstrap", 8, 7, (b"b", Some(boot)), (b"b", Some(boot)));
        assert(!result); // checks receiver_reexecution_rule as receiver_boot_identity with check_receiver_boot_identity in receiver_reexecution_contract definition of enforcement::allow_receiver_reexecution
    }

    pub fn check_generation_order() {
        let result = generation_at_least(b"", b"");
        assert(result); // checks generation_order_rule as generation_order with check_generation_order in generation_order_contract
    }

    pub fn check_receiver_reset() {
        let result = rebind_state(3);
        assert(result == Some(0)); // checks rebound_state_rule as receiver_reset with check_receiver_reset in receiver_reset_contract
    }

    pub fn check_generation_reclaim() {
        let result = generation_reclaim(7, 8);
        assert(result == GenerationReclaim::Refuse); // checks generation_reclaim_rule as generation_reclaim with check_generation_reclaim in generation_reclaim_contract
    }

    pub fn check_installation_authority() {
        let result = installation_authority(InstallationEvidence::Completed, Some((b"marker", false)));
        assert(result.is_err()); // checks installation_authority_rule as installation_authority with check_installation_authority in installation_authority_contract
    }

    pub fn check_restart_latch() {
        let result = restart_expired_prefix(&[600, 600, 600, 600, 600]);
        assert(result.is_none()); // checks restart_history_rule as restart_latch with check_restart_latch in restart_latch_contract
    }

    pub fn check_git_selector(input_0: &[u8])
        requires input_0@ == seq![45u8, 109u8, 97u8, 105u8, 110u8],
    {
        let result = valid_git_selector(input_0, false);
        assert(!result); // checks git_selector_rule as git_selector with check_git_selector in git_selector_contract
    }

    pub fn check_retained_helper() {
        let result = is_retained_helper_root(b"project/tmp/arg0");
        assert(!result); // checks retained_helper_rule as retained_helper with check_retained_helper in retained_helper_contract
    }

    pub fn check_agent_environment(name: &str, value: &str)
        requires name.spec_bytes() == seq![65u8], value.spec_bytes() == seq![120u8, 0u8, 121u8],
    {
        let result = valid_agent_environment(name, value);
        assert(value.spec_bytes()[1] == 0);
        assert(!result); // checks agent_environment_rule as agent_environment with check_agent_environment in agent_environment_contract
    }

    pub fn check_reserved_environment(name: &str)
        requires name.spec_bytes() == b"NYXID_"@,
    {
        let result = reserved_environment(name);
        assert(result); // checks reserved_environment_rule as reserved_environment with check_reserved_environment in reserved_environment_contract
    }

    pub fn check_credential_metadata() {
        let result = credential_metadata(CredentialRefusal::InstallationPending);
        assert(result.0@ == "install_not_completed"@); // checks credential_metadata_rule as credential_metadata with check_credential_metadata in credential_metadata_contract
    }

    pub fn check_lower_hex(input_0: &[u8])
        requires input_0@ == seq![70u8, 70u8],
    {
        let result = lower_hex(input_0, 2);
        assert(!result); // checks lower_hex_rule as lower_hex with check_lower_hex in lower_hex_contract
    }

    pub fn check_command_receipt() {
        let result = valid_command_receipt(0, 0, 1, b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert(!result); // checks command_receipt_rule as command_receipt with check_command_receipt in command_receipt_contract
    }

    pub fn check_proxy_segment(segment: &[u8])
        requires segment@ == seq![37u8, 50u8, 53u8, 50u8, 101u8, 37u8, 50u8, 53u8, 50u8, 101u8],
    {
        let result = unsafe_segment(segment);
        let ghost once = seq![37u8, 50u8, 101u8, 37u8, 50u8, 101u8];
        let ghost twice = seq![46u8, 46u8];
        reveal_with_fuel(decode_suffix, 7);
        assert(decode_suffix(seq![37u8, 50u8, 53u8, 50u8, 101u8, 37u8, 50u8, 53u8, 50u8, 101u8], 0) == Some(once));
        assert(decode_suffix(once, 0) == Some(twice));
        assert(dot_segment(twice));
        assert(has_percent_before(segment@, segment@.len() as int)) by {
            assert(segment@[0] == 37);
        }
        assert(has_percent_before(once, once.len() as int)) by {
            assert(once[0] == 37);
        }
        proof {
            disclose_segment_rule(twice);
            disclose_segment_rule(once);
            disclose_segment_rule(segment@);
        }
        assert(result); // checks proxy_segment_rule as proxy_segment with check_proxy_segment in proxy_segment_contract
    }

    pub fn check_proxy_percent_present(segment: &[u8])
        requires segment@ == seq![37u8],
    {
        let result = has_percent(segment);
        assert(segment@[0] == 37);
        assert(result); // checks percent_present_rule as proxy_percent_present with check_proxy_percent_present in proxy_percent_present_contract
    }

    pub fn check_proxy_decoded_segment(segment: &[u8])
        requires segment@ == seq![127u8],
    {
        let result = unsafe_decoded_segment(segment);
        assert(segment@[0] == 127);
        assert(result); // checks decoded_segment_rule as proxy_decoded_segment with check_proxy_decoded_segment in proxy_decoded_segment_contract
    }

    pub fn check_proxy_percent_decode(value: &[u8])
        requires value@ == seq![120u8, 37u8, 52u8, 49u8],
    {
        let result = percent_decode(value);
        reveal_with_fuel(decode_suffix, 4);
        let ghost expected = seq![120u8, 65u8];
        assert(decode_suffix(seq![120u8, 37u8, 52u8, 49u8], 0) == Some(expected));
        assert(result.is_some() && result.unwrap()@ == expected); // checks percent_decode_rule as proxy_percent_decode with check_proxy_percent_decode in proxy_percent_decode_contract
    }

    pub fn check_proxy_hex_digit() {
        let result = hex_value(b'A');
        assert(result == Some(10)); // checks hex_digit_rule as proxy_hex_digit with check_proxy_hex_digit in proxy_hex_digit_contract
        let last_lower = hex_value(b'f');
        assert(last_lower == Some(15));
        let zero = hex_value(b'0');
        assert(zero == Some(0));
        let outside = hex_value(b'G');
        assert(outside.is_none());
    }

    pub fn check_fence_encoding() {
        let result = encode_fence(258);
        assert(result@[6] == 1 && result@[7] == 2); // checks fence_encoding_rule as fence_encoding with check_fence_encoding in fence_encoding_contract
    }

    pub fn check_fence_decoding(bytes: &[u8])
        requires bytes@ == seq![0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8],
    {
        let result = decode_fence(bytes);
        assert(result.is_none()); // checks fence_decoding_rule as fence_decoding with check_fence_decoding in fence_decoding_contract
    }

    pub fn check_terminal_failure(code: &[u8], detail: &str)
        requires code@ == seq![97u8], detail@ == seq!['x'],
    {
        let result = terminal_install_failure(code, detail, true);
        assert(!result); // checks terminal_failure_rule as terminal_failure with check_terminal_failure in terminal_failure_contract
    }

    pub fn check_guarded_chunk(bytes: &[u8])
        requires bytes@.len() == 1,
    {
        let result = guarded_chunk(bytes, bytes, true);
        assert(matches_at(bytes@, bytes@, 0));
        assert(result.is_none()); // checks guarded_chunk_rule as guarded_chunk with check_guarded_chunk in guarded_chunk_contract
    }

    pub fn check_proxy_header() {
        let result = proxy_header(b"authorization");
        assert(result.0); // checks proxy_header_rule as proxy_header with check_proxy_header in proxy_header_contract
    }

    pub fn check_proxy_content_encoding() {
        let result = proxy_content_encoded(Some(b"identity"));
        assert(!result); // checks proxy_content_encoding_rule as proxy_content_encoding with check_proxy_content_encoding in proxy_content_encoding_contract
    }

    pub fn check_exact_bytes() {
        let result = exact_bytes(b"abc", b"ab");
        assert(!result); // checks exact_bytes_rule as exact_bytes with check_exact_bytes in exact_bytes_contract
    }

    pub fn check_file_scope() {
        let result = file_scope(true, true, &[], b"runtime-state", false);
        assert(result == FileScope::PrivateState); // checks file_scope_rule as file_scope with check_file_scope in file_scope_contract
    }

    pub fn check_ledger_replay() {
        let result = ledger_replay(
            ReplayIdentity { scope: b"s", action: b"a", origin: b"o", fingerprint: b"f", descendants: 1 },
            ReplayIdentity { scope: b"s", action: b"a", origin: b"o", fingerprint: b"f", descendants: 2 },
            false,
        );
        assert(result == ReplayAdmission::Mismatch); // checks ledger_replay_rule as ledger_replay with check_ledger_replay in ledger_replay_contract
    }

    pub fn check_checkpoint_payload() {
        let result = checkpoint_payload(2, 3, 5);
        assert(result == Ok(5)); // checks checkpoint_payload_rule as checkpoint_payload with check_checkpoint_payload in checkpoint_payload_contract
    }

    pub fn check_platform_service() {
        let result = platform_service_matches(b"catalog", true, b"slug", b"service", Some(b"catalog"));
        assert(!result); // checks platform_service_rule as platform_service with check_platform_service in platform_service_contract
    }

    pub fn check_unique_service() {
        let result = unique_platform_service(Some(1u8), Some(2u8));
        assert(result.is_none()); // checks unique_service_rule as unique_service with check_unique_service in unique_service_contract
    }

    pub fn check_ledger_binding() {
        let result = ledger_binding([1; 8], None);
        assert(result.is_some() && result.unwrap().0@[0] == 0); // checks ledger_binding_rule as ledger_binding with check_ledger_binding in ledger_binding_contract
    }

    pub fn check_ownership_session() {
        let result = ownership_session_current(true, true, true, false, true, false);
        assert(!result); // checks ownership_session_rule as ownership_session with check_ownership_session in ownership_session_contract
    }

    pub fn check_initial_generation() {
        let result = initial_home_generation(2);
        assert(!result); // checks initial_generation_rule as initial_generation with check_initial_generation in initial_generation_contract
    }

    pub fn check_bootstrap_receipt(request: &[u8], restore: &[u8])
        requires lowercase_hex(request@, 64), lowercase_hex(restore@, 64),
    {
        let result = bootstrap_receipt_valid(1, false, false, request, restore, false);
        assert(!result); // checks bootstrap_receipt_rule as bootstrap_receipt with check_bootstrap_receipt in bootstrap_receipt_contract
    }

    pub fn check_unsafe_path(path: &str)
        requires path.spec_bytes() == seq![47u8, 46u8, 46u8, 47u8],
    {
        let result = unsafe_path(path);
        let ghost dotdot = path.spec_bytes().subrange(1, 3);
        assert(dotdot =~= seq![46u8, 46u8]);
        proof { disclose_segment_rule(dotdot); }
        assert(unsafe_path_segment(path.spec_bytes(), 1, 3));
        assert(result); // checks unsafe_path_rule as unsafe_path with check_unsafe_path in unsafe_path_contract
    }

    pub fn check_github_route() {
        let result = github_route_matches(b"api-github", true, b"catalog", b"service");
        assert(result); // checks github_route_rule as github_route with check_github_route in github_route_contract
        let named_id = github_route_matches(b"catalog", true, b"catalog", b"service");
        assert(!named_id);
        let bare_service = github_route_matches(b"service", false, b"catalog", b"service");
        assert(bare_service);
    }

    pub fn check_mutation_scope_id(id: &str)
        requires id.spec_bytes().len() == 256,
            forall|at: int| 0 <= at < 256 ==> !scope_control_at(id.spec_bytes(), at),
    {
        let result = mutation_scope_id(id);
        assert(result); // checks mutation_scope_id_rule as mutation_scope_id with check_mutation_scope_id in mutation_scope_id_contract
    }

    pub fn check_mutation_envelope() {
        let result = mutation_envelope(7, 7, b"", 1);
        assert(!result); // checks mutation_envelope_rule as mutation_envelope with check_mutation_envelope in mutation_envelope_contract
        let future_origin = mutation_envelope(8, 7, b"", 1);
        assert(!future_origin);
    }

    pub fn check_workspace_admission() {
        let result = workspace_admission(true, Descendants::Invalidate);
        assert(result == Some(true)); // checks workspace_admission_rule as workspace_admission with check_workspace_admission in workspace_admission_contract
        let activation = workspace_admission(true, Descendants::ActivateOnSuccess);
        assert(activation == Some(false));
        let preservation = workspace_admission(true, Descendants::Preserve);
        assert(preservation == None);
        let other = workspace_admission(false, Descendants::Invalidate);
        assert(other == None);
    }

    pub fn check_descendants_code() {
        let code = Descendants::Invalidate.value();
        assert(code == 1); // checks descendants_code_rule as descendants_code with check_descendants_code in descendants_code_contract
        let preserved = Descendants::Preserve.value();
        assert(preserved == 0);
        let activated = Descendants::ActivateOnSuccess.value();
        assert(activated == 2);
    }

    pub fn check_home_binding() {
        let result = home_binding_valid((2, b"s", b"foreign"), (2, b"s", b"home"), 3, None);
        assert(!result); // checks home_binding_rule as home_binding with check_home_binding in home_binding_contract
        let same = home_binding_valid((2, b"s", b"home"), (2, b"s", b"home"), 3, None);
        assert(same);
    }

    pub fn check_install_record_identity() {
        let result = install_record_identity((1, b"s"), (2, b"s"));
        assert(!result); // checks install_record_identity_rule as install_record_identity with check_install_record_identity in install_record_identity_contract
        let current = install_record_identity((2, b"s"), (2, b"s"));
        assert(current);
    }

    pub fn check_install_receipt_identity() {
        let result = install_receipt_identity((b"op", b"hash", 2), (b"op", b"hash", 1));
        assert(!result); // checks install_receipt_identity_rule as install_receipt_identity with check_install_receipt_identity in install_receipt_identity_contract
        let matching = install_receipt_identity((b"op", b"hash", 1), (b"op", b"hash", 1));
        assert(matching);
    }

    pub fn check_admission_fence_present() {
        let result = admission_fence_present(1);
        assert(result); // checks admission_fence_present_rule as admission_fence_present with check_admission_fence_present in admission_fence_present_contract
        let absent = admission_fence_present(0);
        assert(!absent);
    }

    pub fn check_admission_fence() {
        let result = admission_fence_refusal(2, 3, Some(5));
        assert(result == Some(3)); // checks admission_fence_rule as admission_fence with check_admission_fence in admission_fence_contract
        let historical = admission_fence_refusal(3, 3, Some(5));
        assert(historical == Some(5));
        let admitted = admission_fence_refusal(5, 3, Some(5));
        assert(admitted == None);
    }

}
