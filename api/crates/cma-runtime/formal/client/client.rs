use cma_runtime::admission::*;
use cma_runtime::decisions::*;
use cma_runtime::discard::*;
use cma_runtime::enforcement::*;
use cma_runtime::proxy_path::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn check_owner_admission(epoch: u64, incoming: u64, exact_owner: bool, retired: bool) {
        let replay = admit_owner(Some(7), 7, true, true);
        assert(!replay); // checks owner_is_admissible as owner_admission with check_owner_admission in owner_admission_contract
        let renewed = admit_owner(Some(7), 7, true, false);
        assert(renewed);
        let replacement = admit_owner(Some(7), 8, false, true);
        assert(replacement);
        let candidate = admit_owner(Some(epoch), incoming, exact_owner, retired);
        assert(candidate ==> incoming >= epoch);
        assert(candidate && incoming == epoch ==> exact_owner && !retired);
    }

    pub fn check_owner_revocation(epoch: u64, incoming: u64, exact_owner: bool) {
        let result = revoke_owner(Some(7), 7, false);
        assert(result == Revocation::RefuseConflictingOwner); // checks owner_revocation with check_owner_revocation in owner_revocation_contract
        let stale = revoke_owner(Some(7), 6, false);
        assert(stale == Revocation::IgnoreObsolete);
        let exact = revoke_owner(Some(7), 7, true);
        assert(exact == Revocation::Record);
        let candidate = revoke_owner(Some(epoch), incoming, exact_owner);
        assert(incoming < epoch ==> candidate == Revocation::IgnoreObsolete);
        assert(incoming == epoch && !exact_owner ==> candidate == Revocation::RefuseConflictingOwner);
    }

    pub fn check_fence(accepted: u64, current: u64) {
        let result = stale_fence(8, 8);
        assert(result.is_none()); // checks fence_refusal with check_fence in fence_refusal_contract
        let below = stale_fence(7, 8);
        assert(below == Some(8));
        let candidate = stale_fence(accepted, current);
        assert(accepted < current ==> candidate == Some(current));
        assert(accepted >= current ==> candidate.is_none());
    }

    pub fn check_ledger_begin(state: i64, has_outcome: bool) {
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
        let disposition = begin_ledger_entry(state, has_outcome);
        assert(disposition == LedgerBegin::Replay ==> has_outcome && 2 <= state <= 4);
        assert(disposition == LedgerBegin::Resume ==> !has_outcome && state == 1);
    }

    pub fn check_failure_window(age: u64) {
        let result = restart_failure_expired(600);
        assert(result); // checks failure_window with check_failure_window in restart_window_contract
        let retained = restart_failure_expired(599);
        assert(!retained);
        let expired = restart_failure_expired(age);
        assert(expired == (age >= 600));
    }

    pub fn check_healthy_period(age: u64) {
        let result = restart_healthy(60);
        assert(result); // checks healthy_period with check_healthy_period in restart_window_contract
        let early = restart_healthy(59);
        assert(!early);
        let reset = restart_healthy(age);
        assert(reset == (age >= 60));
    }

    pub fn check_retry_schedule(failures: usize, prior: u64, healthy: bool) {
        let stop = restart_delay(5, 16, true);
        assert(stop.is_none()); // checks retry_schedule with check_retry_schedule in restart_delay_contract
        let last = restart_delay(4, 16, false);
        assert(last == Some(RetryDelay { wait_seconds: 16, next_seconds: 16 }));
        let renewed = restart_delay(4, 16, true);
        assert(renewed == Some(RetryDelay { wait_seconds: 1, next_seconds: 2 }));
        let delay = restart_delay(failures, prior, healthy);
        assert(delay.is_some() <==> failures < 5);
        assert(delay.is_some() ==> delay.unwrap().next_seconds <= 16);
    }

    pub fn check_component(bytes: &[u8]) {
        let result = safe_component(&[46u8, 97u8]);
        assert(!result); // checks safe_component_name as component_name with check_component in path_component_contract
        let accepted = safe_component(&[97u8]);
        assert(accepted);
        let candidate = safe_component(bytes);
        assert(candidate ==> 1 <= bytes@.len() <= 64 && bytes@[0] != 46);
    }

    pub fn check_credential_request(length: usize, requested: bool, available: bool) {
        let result = credential_request(0, true, false);
        assert(result == Err(CredentialRefusal::InvalidOperation)); // checks credential_request_order with check_credential_request in credential_request_contract
        let unavailable = credential_request(256, true, false);
        assert(unavailable == Err(CredentialRefusal::GithubRouteUnavailable));
        let accepted = credential_request(256, false, false);
        assert(accepted == Ok(()));
        let route = credential_request(length, requested, available);
        assert(route.is_ok() ==> 1 <= length <= 256 && (requested ==> available));
        assert(length > 256 ==> route == Err(CredentialRefusal::InvalidOperation));
    }

    pub fn check_credential_phase(phase: Phase) {
        let first = credential_plan(Phase::Installed);
        assert(match first { Ok(steps) => steps@[0] == Some(CredentialStep::BindProxies) && steps@[1] == Some(CredentialStep::Deliver) && steps@[2] == Some(CredentialStep::StartProxies) && steps@[3] == Some(CredentialStep::MarkCredentialed), _ => false }); // checks credential_phase with check_credential_phase in credential_phase_contract
        let pending = credential_plan(Phase::Provisioned);
        assert(pending == Err(CredentialRefusal::InstallationPending));
        let later = credential_plan(Phase::Credentialed);
        assert(match later { Ok(steps) => steps@ == seq![Some(CredentialStep::Deliver), None, None, None], _ => false });
        let plan = credential_plan(phase);
        assert(phase == Phase::Provisioned ==> plan == Err(CredentialRefusal::InstallationPending));
        assert(plan.is_ok() ==> plan.unwrap()@[0].is_some());
    }

    pub fn check_supersession(epoch: u64, next: u64, exact_owner: bool, retired: bool) {
        let exact = supersedes_session(Some(8), Some(8), true, false);
        assert(!exact); // checks session_supersession with check_supersession in session_supersession_contract
        let revoked = supersedes_session(Some(8), Some(8), true, true);
        assert(revoked);
        let replaced = supersedes_session(Some(next), Some(epoch), exact_owner, retired);
        assert(replaced ==> next >= epoch);
        assert(next == epoch && exact_owner && !retired ==> !replaced);
    }

    pub fn check_announcement(epoch: u64, next: u64, owner: bool, retired: bool, revoke: bool) {
        let identical = advance_announcement(Some(8), 8, true, false, false);
        assert(!identical); // checks announcement_advances with check_announcement in announcement_contract
        let revoked = advance_announcement(Some(8), 8, true, false, true);
        assert(revoked);
        let advanced = advance_announcement(Some(epoch), next, owner, retired, revoke);
        assert(advanced ==> next >= epoch);
        assert(advanced && next == epoch ==> owner && !retired && revoke);
    }

    pub fn check_origin(origin: u64, offered: u64) {
        let exact = valid_origin_fence(7, 7);
        assert(exact); // checks origin_is_valid with check_origin in origin_fence_contract
        let zero = valid_origin_fence(0, 7);
        assert(!zero);
        let valid = valid_origin_fence(origin, offered);
        assert(valid ==> origin > 0 && origin <= offered);
    }

    pub fn check_relative_bytes(bytes: &[u8]) {
        let result = relative_path_bytes(&[97u8, 92u8, 98u8]);
        assert(!result); // checks relative_byte_envelope with check_relative_bytes in relative_path_contract
        let accepted = relative_path_bytes(&[97u8, 47u8, 98u8]);
        assert(accepted);
        let candidate = relative_path_bytes(bytes);
        assert(candidate ==> 1 <= bytes@.len() <= 1024);
    }

    pub fn check_recover_install_phase(recorded: bool, ready: bool) {
        let unready = recover_install_phase(true, false);
        assert(unready.is_none()); // checks recovered_phase with check_recover_install_phase in recover_install_phase_contract
        let installed = recover_install_phase(true, true);
        assert(installed == Some(Phase::Installed));
        let absent = recover_install_phase(false, true);
        assert(absent == Some(Phase::Provisioned));
        let phase = recover_install_phase(recorded, ready);
        assert(phase.is_none() <==> recorded && !ready);
        assert(!recorded ==> phase == Some(Phase::Provisioned));
    }

    pub fn check_reconcile_install_phase(current: Phase) {
        let credentialed = reconcile_install_phase(Phase::Installed, Phase::Credentialed);
        assert(credentialed == Some(Phase::Credentialed)); // checks reconciled_phase with check_reconcile_install_phase in reconcile_install_phase_contract
        let lost = reconcile_install_phase(Phase::Provisioned, Phase::Credentialed);
        assert(lost.is_none());
        let reconciled = reconcile_install_phase(Phase::Installed, current);
        assert(reconciled.is_some());
        assert(current == Phase::Credentialed ==> reconciled == Some(Phase::Credentialed));
    }
    pub fn check_archive_slot(bytes: &[u8]) {
        let result = archive_slot(&[97u8, 46u8, 98u8]);
        assert(!result); // checks retained_alias_slot with check_archive_slot in archive_slot_contract
        let accepted = archive_slot(&[97u8, 95u8, 98u8]);
        assert(accepted);
        let candidate = archive_slot(bytes);
        assert(candidate ==> bytes@.len() > 0);
    }

    pub fn check_protected_path(path: &[u8], protected: &[u8]) {
        let result = protected_path(&[99u8, 109u8, 97u8], &[99u8, 109u8, 97u8, 47u8, 46u8, 99u8, 109u8, 97u8], true);
        assert(result); // checks protected_path_rule as protected_path with check_protected_path in protected_path_contract
        let read = protected_path(&[99u8, 109u8, 97u8], &[99u8, 109u8, 97u8, 47u8, 46u8, 99u8, 109u8, 97u8], false);
        assert(!read);
        let child = protected_path(path, protected, false);
        let deletion = protected_path(path, protected, true);
        assert(child ==> deletion);
        let root = protected_path(&[], protected, true);
        assert(root);
    }

    pub fn check_file_identity(
        witness: &str, configured_witness: &[u8], good: &[u8], bad: &[u8],
        sandbox: &str, configured: &[u8], generation: u64, expected: u64, boot: &[u8],
    )
        requires witness@ == seq!['s','b'], witness.spec_bytes() == seq![115u8, 98u8],
            configured_witness@ == seq![115u8, 98u8],
            good@.len() == 32, bad@.len() == 32,
            forall|i:int| 0 <= i < 32 ==> #[trigger] good@[i] == 70,
            forall|i:int| 0 <= i < 32 ==> #[trigger] bad@[i] == 71,
    {
        assert(bad@[0] == 71);
        let refused = runtime_identity_matches(witness, configured_witness, 7, 7, bad);
        assert(!refused); // checks file_identity_rule as file_identity with check_file_identity in file_identity_contract
        assert(!identity_control(witness@, 2)) by {
            if identity_control(witness@,2) {
                let ghost i = choose|i:int| 0 <= i < 2 && ((#[trigger] witness@[i]) as u32 <= 31 || 127 <= witness@[i] as u32 <= 159);
                assert(witness@[i] == 's' || witness@[i] == 'b');
            }
        }
        assert forall|i:int| 0 <= i < 32 implies boot_digit(#[trigger] good@[i]) by {
            assert(good@[i] == 70);
        }
        assert(witness.spec_bytes().len() == 2);
        assert forall|i:int| 0 <= i < 2 implies #[trigger] witness.spec_bytes()[i] == configured_witness@[i] by {}
        let matched = runtime_identity_matches(witness, configured_witness, 7, 7, good);
        assert(matched);
        let zero = runtime_identity_matches(witness, configured_witness, 0, 0, good);
        assert(!zero);
        let accepted = runtime_identity_matches(sandbox, configured, generation, expected, boot);
        assert(accepted ==> generation > 0 && generation == expected && sandbox.spec_bytes().len() == configured@.len() && boot@.len() == 32);
        assert forall|i:int| accepted && 0 <= i < 32 implies #[trigger] boot@[i] <= 102 by {}
        assert forall|i:int| accepted && 0 <= i < configured@.len() implies #[trigger] sandbox.spec_bytes()[i] == configured@[i] by {
            assert(sandbox.spec_bytes()[0+i] == configured@[i]);
        }
    }

    pub fn check_removal_budget(remaining: usize, depth: usize) {
        let result = removal_budget(1, 65);
        assert(result.is_none()); // checks removal_budget_rule as removal_budget with check_removal_budget in removal_budget_contract
        let last = removal_budget(1, 64);
        assert(last == Some(0));
        let budget = removal_budget(remaining, depth);
        assert(budget.is_some() ==> depth <= 64 && budget.unwrap() + 1 == remaining);
    }

    pub fn check_shared_file_read(providers: &[&[u8]])
        requires
            providers@.len() == 1,
            providers@[0]@ == seq![97u8,47u8,46u8,46u8],
    {
        let public: &[u8] = &[102u8];
        assert(providers@[0]@.len() == 4);
        assert(providers@[0]@[1] == 47 && providers@[0]@[2] == 46 && providers@[0]@[3] == 46);
        assert(bad_provider_byte(providers@[0]@, 2));
        assert(exists|i: int| 0 <= i < providers@[0]@.len() && bad_provider_byte(providers@[0]@, i));
        assert(provider_exclusion_blocks(providers@[0], public@, false));
        assert(exists|i: int| 0 <= i < providers@.len()
            && provider_exclusion_blocks(#[trigger] providers@[i], public@, false));
        let refused = may_use_shared_file_read(true, false, providers, public);
        assert(!refused); // checks shared_file_read_rule as shared_file_read with check_shared_file_read in shared_file_read_contract
        assert(public@.len() == 1 && public@[0] == 102);
        assert(!protected_path_rule(public@, b".cma"@, false, true));
        assert(!protected_path_rule(public@, b"cma/.cma"@, false, true));
        let allowed = may_use_shared_file_read(true, false, &[], public);
        assert(allowed);
        let private = may_use_shared_file_read(true, false, &[], b".cma");
        assert(!private);
        let not_retained = may_use_shared_file_read(false, false, providers, public);
        assert(!not_retained);
    }

    pub fn check_preserve_mode(value: Option<&[u8]>) {
        let result = preserve_mode(Some(b"true"));
        assert(result == Ok(true)); // checks preserve_mode_rule as preserve_mode with check_preserve_mode in preserve_mode_contract
        let unknown = preserve_mode(Some(b"yes"));
        assert(unknown.is_err());
        let setting = preserve_mode(value);
        assert(value.is_none() ==> setting == Ok(false));
    }

    pub fn check_bytes_at(value: &[u8], expected: &[u8], start: usize) {
        let result = bytes_at(&[97u8], &[97u8], 1);
        assert(!result); // checks bytes_at_rule as bytes_at with check_bytes_at in bytes_at_contract
        let end = bytes_at(&[97u8, 98u8, 99u8], &[98u8, 99u8], 1);
        assert(end);
        let found = bytes_at(value, expected, start);
        assert(found ==> start as int + expected@.len() <= value@.len());
    }

    pub fn check_response_contains() {
        let result = response_contains(b"abcd", b"");
        assert(!result); // checks response_contains_rule as response_contains with check_response_contains in response_contains_contract
    }

    pub fn check_response_release(pending: usize, size: usize, ended: bool) {
        let result = response_release(7, 4, false);
        assert(result == 4); // checks response_release_rule as response_release with check_response_release in response_release_contract
        let released = response_release(pending, size, ended);
        assert(released <= pending);
        assert(ended ==> released == pending);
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

    pub fn check_generation_order(prior: &[u8]) {
        let result = generation_at_least(b"", b"");
        assert(result); // checks generation_order_rule as generation_order with check_generation_order in generation_order_contract
        let shorter = generation_at_least(b"", b"x");
        assert(!shorter);
        let initial = generation_at_least(b"", prior);
        assert(initial ==> prior@.len() == 0);
    }

    pub fn check_receiver_reset(state: i64) {
        let result = rebind_state(3);
        assert(result == Some(0)); // checks rebound_state_rule as receiver_reset with check_receiver_reset in receiver_reset_contract
        let refused = rebind_state(4);
        assert(refused.is_none());
        let rebound = rebind_state(state);
        assert(rebound.is_none() <==> state == 4);
    }

    pub fn check_receiver_update(scope: &str, operation: &str, generation: &[u8], boot_id: Option<&str>, state: i64) {
        let completed = receiver_update("workspace", "initialize", (b"generation", Some("boot")), 2);
        assert(completed.is_some());
        let row = completed.unwrap();
        assert(row.outcome.is_none()); // checks receiver_update_rule as receiver_update with check_receiver_update in receiver_update_contract
        assert(row.terminal_rank.is_none());
        assert(row.scope == "workspace" && row.operation == "initialize");
        assert(row.boot_id == Some("boot") && row.generation@ == b"generation"@ && row.state == 0);
        let started = receiver_update("workspace", "initialize", (b"generation", Some("boot")), 1);
        assert(started.is_some() && started.unwrap().state == 1);
        let uncertain = receiver_update("workspace", "initialize", (b"generation", Some("boot")), 4);
        assert(uncertain.is_none());
        let candidate = receiver_update(scope, operation, (generation, boot_id), state);
        assert(candidate.is_some() <==> state != 4);
        if let Some(row) = candidate {
            assert(row.scope == scope && row.operation == operation);
            assert(row.generation@ == generation@ && row.boot_id == boot_id);
            assert(row.outcome.is_none() && row.terminal_rank.is_none());
            assert(state == 1 ==> row.state == 1);
        }
    }

    pub fn check_generation_reclaim(requested: u64, stored: u64) {
        let result = generation_reclaim(7, 8);
        assert(result == GenerationReclaim::Refuse); // checks generation_reclaim_rule as generation_reclaim with check_generation_reclaim in generation_reclaim_contract
        let advance = generation_reclaim(9, 8);
        assert(advance == GenerationReclaim::Advance);
        let decision = generation_reclaim(requested, stored);
        assert(requested < stored ==> decision == GenerationReclaim::Refuse);
        assert(requested == stored ==> decision == GenerationReclaim::Keep);
    }

    pub fn check_installation_authority(evidence: InstallationEvidence, marker: &[u8]) {
        let result = installation_authority(InstallationEvidence::Completed, Some((b"marker", false)));
        assert(result.is_err()); // checks installation_authority_rule as installation_authority with check_installation_authority in installation_authority_contract
        let done = installation_authority(InstallationEvidence::Completed, None);
        assert(done == Ok(true));
        let restored = installation_authority(evidence, Some((marker, false)));
        assert(restored != Ok(true));
    }

    pub fn check_restart_latch() {
        let result = restart_expired_prefix(&[600, 600, 600, 600, 600]);
        assert(result.is_none()); // checks restart_history_rule as restart_latch with check_restart_latch in restart_latch_contract
    }

    pub fn check_git_selector(value: &str, main_ref: &str, nbsp: &str)
        requires main_ref@ == seq!['m','a','i','n'], main_ref.spec_bytes() == seq![109u8,97u8,105u8,110u8],
            nbsp@ == seq!['p','\u{a0}','b'], nbsp.spec_bytes() == b"p\xc2\xa0b"@,
    {
        assert(nbsp@[1] == '\u{a0}');
        assert(forbidden_git_scalar(nbsp@[1]));
        assert(forbidden_selector(nbsp@,3));
        let rejected = valid_git_selector(nbsp);
        assert(!rejected); // checks git_selector_rule as git_selector with check_git_selector in git_selector_contract
        assert(main_ref@.len() == 4);
        assert(main_ref.spec_bytes().len() == 4);
        assert(main_ref.spec_bytes()[0] == 109);
        assert(!forbidden_selector(main_ref@, 4)) by {
            if forbidden_selector(main_ref@,4) {
                let ghost i = choose|i:int| 0 <= i < 4 && forbidden_git_scalar(main_ref@[i]);
                assert(main_ref@[i] == 'm' || main_ref@[i] == 'a' || main_ref@[i] == 'i' || main_ref@[i] == 'n');
            }
        }
        let good = valid_git_selector(main_ref);
        assert(good);
        let valid = valid_git_selector(value);
        assert(valid ==> 1 <= value.spec_bytes().len() <= 255 && value.spec_bytes()[0] != 45);
        assert forall|i:int| valid && 0 <= i < value@.len() implies #[trigger] value@[i] != '\u{a0}' && value@[i] != '\u{202f}' by {}
    }

    pub fn check_retained_helper(path: &[u8]) {
        let result = is_retained_helper_root(b"project/tmp/arg0");
        assert(!result); // checks retained_helper_rule as retained_helper with check_retained_helper in retained_helper_contract
        let legacy = is_retained_helper_root(b".codex/tmp/arg0");
        assert(legacy);
        let retained = is_retained_helper_root(path);
        assert(retained ==> path@.len() >= b".codex/tmp/arg0"@.len());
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

    pub fn check_credential_metadata(reason: CredentialRefusal) {
        let result = credential_metadata(CredentialRefusal::InstallationPending);
        assert(result.0@ == "install_not_completed"@); // checks credential_metadata_rule as credential_metadata with check_credential_metadata in credential_metadata_contract
        let metadata = credential_metadata(reason);
        assert(reason == CredentialRefusal::InvalidOperation ==> metadata.0@ == "credential_operation_invalid"@);
        assert(reason == CredentialRefusal::InstallationPending ==> metadata.0@ == "install_not_completed"@);
    }

    pub fn check_lower_hex(bytes: &[u8], width: usize) {
        let result = lower_hex(&[70u8, 70u8], 2);
        assert(!result); // checks lower_hex_rule as lower_hex with check_lower_hex in lower_hex_contract
        let accepted = lower_hex(&[102u8, 102u8], 2);
        assert(accepted);
        let valid = lower_hex(bytes, width);
        assert(valid ==> bytes@.len() == width);
    }

    pub fn check_command_receipt(slot: usize, index: u32, status: i32, out: &[u8], err: &[u8]) {
        let result = valid_command_receipt(0, 0, 1, b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert(!result); // checks command_receipt_rule as command_receipt with check_command_receipt in command_receipt_contract
        let valid = valid_command_receipt(slot, index, status, out, err);
        assert(valid ==> status == 0 && index as int <= slot as int);
        assert(valid ==> out@.len() == 64 && err@.len() == 64);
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

    pub fn check_proxy_percent_present(segment: &[u8]) {
        let result = has_percent(&[37u8]);
        assert(result); // checks percent_present_rule as proxy_percent_present with check_proxy_percent_present in proxy_percent_present_contract
        let ordinary = has_percent(&[112u8, 108u8, 97u8, 105u8, 110u8]);
        assert(!ordinary);
        let contains = has_percent(segment);
        assert(contains ==> segment@.len() > 0);
    }

    pub fn check_proxy_decoded_segment(segment: &[u8]) {
        let result = unsafe_decoded_segment(&[127u8]);

        assert(result); // checks decoded_segment_rule as proxy_decoded_segment with check_proxy_decoded_segment in proxy_decoded_segment_contract
        let ordinary = unsafe_decoded_segment(&[97u8]);
        assert(!ordinary);
        let candidate = unsafe_decoded_segment(segment);
        assert(segment@.len() > 0 && segment@[0] == 127 ==> candidate) by {
            if segment@.len() > 0 && segment@[0] == 127 {
                assert(forbidden_segment_byte(segment@[0]));
            }
        }
    }

    pub fn check_proxy_percent_decode(value: &[u8]) {
        let result = percent_decode(&[120u8, 37u8, 52u8, 49u8]);
        reveal_with_fuel(decode_suffix, 4);
        let ghost expected = seq![120u8, 65u8];
        assert(decode_suffix(seq![120u8, 37u8, 52u8, 49u8], 0) == Some(expected));
        assert(result.is_some() && result.unwrap()@ == expected); // checks percent_decode_rule as proxy_percent_decode with check_proxy_percent_decode in proxy_percent_decode_contract
        let truncated = percent_decode(&[37u8]);
        assert(truncated.is_none());
        let candidate = percent_decode(value);
        assert(candidate.is_some() ==> candidate.unwrap()@.len() <= value@.len());
    }

    pub fn check_proxy_hex_digit(digit: u8) {
        let result = hex_value(b'A');
        assert(result == Some(10)); // checks hex_digit_rule as proxy_hex_digit with check_proxy_hex_digit in proxy_hex_digit_contract
        let last_lower = hex_value(b'f');
        assert(last_lower == Some(15));
        let zero = hex_value(b'0');
        assert(zero == Some(0));
        let outside = hex_value(b'G');
        assert(outside.is_none());
        let decoded = hex_value(digit);
        assert(decoded.is_some() ==> decoded.unwrap() <= 15);
        assert(48 <= digit <= 57 ==> decoded.is_some() && decoded.unwrap() == digit - 48);
    }

    pub fn check_fence_encoding(fence: u64) {
        let result = encode_fence(258);
        assert(result@[6] == 1 && result@[7] == 2); // checks fence_encoding_rule as fence_encoding with check_fence_encoding in fence_encoding_contract
        let wire = encode_fence(fence);
        let round_trip = decode_fence(&wire);
        assert(fence > 0 ==> round_trip == Some(fence));
        assert(fence == 0 ==> round_trip.is_none());
    }

    pub fn check_fence_decoding(bytes: &[u8]) {
        let result = decode_fence(&[0; 8]);
        assert(result.is_none()); // checks fence_decoding_rule as fence_decoding with check_fence_decoding in fence_decoding_contract
        let one = decode_fence(&[0, 0, 0, 0, 0, 0, 0, 1]);
        assert(one == Some(1));
        let fence = decode_fence(bytes);
        assert(fence.is_some() ==> bytes@.len() == 8 && fence.unwrap() > 0);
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

    pub fn check_proxy_header(name: &[u8]) {
        let result = proxy_header(b"authorization");
        assert(result.0); // checks proxy_header_rule as proxy_header with check_proxy_header in proxy_header_contract
        let ordinary = proxy_header(b"accept");
        assert(!ordinary.0 && !ordinary.1);
        let headers = proxy_header(name);
        assert(name@.len() == 0 ==> !headers.0 && !headers.1);
    }

    pub fn check_proxy_content_encoding(value: Option<&[u8]>) {
        let result = proxy_content_encoded(Some(b"identity"));
        assert(!result); // checks proxy_content_encoding_rule as proxy_content_encoding with check_proxy_content_encoding in proxy_content_encoding_contract
        let gzip = proxy_content_encoded(Some(b"gzip"));
        assert(gzip);
        let encoded = proxy_content_encoded(value);
        assert(encoded ==> value.is_some());
    }

    pub fn check_exact_bytes(actual: &[u8], expected: &[u8]) {
        let result = exact_bytes(b"abc", b"ab");
        assert(!result); // checks exact_bytes_rule as exact_bytes with check_exact_bytes in exact_bytes_contract
        let identical = exact_bytes(b"abc", b"abc");
        assert(identical);
        let same = exact_bytes(actual, expected);
        assert(same ==> actual@.len() == expected@.len());
        assert forall|i: int| same && 0 <= i < actual@.len() implies #[trigger] actual@[i] == expected@[i] by {
            assert(actual@[0 + i] == expected@[i]);
        }
    }

    pub fn check_provider_path(path: &[u8]) {
        let parent: &[u8] = &[97u8,47u8,46u8,46u8,47u8,98u8];
        assert(parent@.len() == 6);
        assert(bad_provider_byte(parent@, 2));
        assert(exists|k:int| 0 <= k < parent@.len() && bad_provider_byte(parent@, k));
        let invalid = valid_provider_path(parent);
        assert(!invalid); // checks provider_path_rule as provider_path with check_provider_path in provider_path_contract
        let normal_path: &[u8] = &[97u8];
        assert(normal_path@[0] == 97);
        assert(!bad_provider_byte(normal_path@,0));
        let normal = valid_provider_path(normal_path);
        assert(normal);
        let allowed = valid_provider_path(path);
        assert(allowed ==> 1 <= path@.len() <= 1024 && path@[0] != 47);
        assert forall|i:int| allowed && 0 <= i < path@.len() implies #[trigger] path@[i] != 92 by {
            assert(path@[i] != 0);
        }
    }

    pub fn check_file_scope(providers: &[&[u8]], owner: bool, path: &[u8], remove: bool)
        requires
            providers@.len() == 1,
            providers@[0]@ == seq![97u8,47u8,46u8,46u8],
    {
        let public: &[u8] = &[102u8];
        assert(providers@[0]@.len() == 4);
        assert(providers@[0]@[1] == 47 && providers@[0]@[2] == 46 && providers@[0]@[3] == 46);
        assert(bad_provider_byte(providers@[0]@, 2));
        assert(exists|i: int| 0 <= i < providers@[0]@.len() && bad_provider_byte(providers@[0]@, i));
        assert(provider_exclusion_blocks(providers@[0], public@, false));
        assert(exists|i: int| 0 <= i < providers@.len()
            && provider_exclusion_blocks(#[trigger] providers@[i], public@, false));
        let refused = file_scope(false, false, providers, public, false);
        assert(refused == FileScope::Unshared); // checks file_scope_rule as file_scope with check_file_scope in file_scope_contract
        let allowed = file_scope(false, true, providers, path, remove);
        assert(allowed == FileScope::Allow);
        let private = file_scope(true, owner, providers, path, remove);
        assert(private == FileScope::PrivateState);
    }

    pub fn check_ledger_replay(recorded: ReplayIdentity, proposed: ReplayIdentity, parents_match: bool) {
        let result = ledger_replay(
            ReplayIdentity { scope: b"s", action: b"a", origin: b"o", fingerprint: b"f", descendants: 1 },
            ReplayIdentity { scope: b"s", action: b"a", origin: b"o", fingerprint: b"f", descendants: 2 },
            false,
        );
        assert(result == ReplayAdmission::Mismatch); // checks ledger_replay_rule as ledger_replay with check_ledger_replay in ledger_replay_contract
        let ghost different_descendants = recorded.descendants != proposed.descendants;
        let replay = ledger_replay(recorded, proposed, parents_match);
        assert(replay == ReplayAdmission::Current ==> parents_match);
        assert(different_descendants ==> replay == ReplayAdmission::Mismatch);
    }

    pub fn check_checkpoint_payload(offset: u64, length: u64, limit: u64) {
        let result = checkpoint_payload(2, 3, 5);
        assert(result == Ok(5)); // checks checkpoint_payload_rule as checkpoint_payload with check_checkpoint_payload in checkpoint_payload_contract
        let beyond = checkpoint_payload(2, 4, 5);
        assert(beyond == Err(PayloadRefusal::Limit));
        let wrap = checkpoint_payload(u64::MAX, 1, 0);
        assert(wrap == Err(PayloadRefusal::Overflow));
        let end = checkpoint_payload(offset, length, limit);
        assert(end.is_ok() ==> end.unwrap() <= limit && end.unwrap() == offset as int + length as int);
    }

    pub fn check_platform_service(selector: &[u8], slug: &[u8], service: &[u8]) {
        let result = platform_service_matches(b"catalog", true, b"slug", b"service", Some(b"catalog"));
        assert(!result); // checks platform_service_rule as platform_service with check_platform_service in platform_service_contract
        let named = platform_service_matches(b"slug", true, b"slug", b"service", None);
        assert(named);
        let routed = platform_service_matches(selector, true, slug, service, None);
        assert(routed ==> selector@.len() == slug@.len());
    }

    pub fn check_unique_service(first: Option<u8>, second: Option<u8>) {
        let result = unique_platform_service(Some(1u8), Some(2u8));
        assert(result.is_none()); // checks unique_service_rule as unique_service with check_unique_service in unique_service_contract
        let single = unique_platform_service(Some(3u8), None);
        assert(single == Some(3));
        let selected = unique_platform_service(first, second);
        assert(selected.is_some() ==> second.is_none() && selected == first);
    }

    pub fn check_ledger_binding(generation: [u8; 8], boot: Option<&str>) {
        let result = ledger_binding([1; 8], None);
        assert(result.is_some() && result.unwrap().0@[0] == 0); // checks ledger_binding_rule as ledger_binding with check_ledger_binding in ledger_binding_contract
        proof { reveal_strlit(""); }
        assert(""@.len() == 0);
        assert("".spec_bytes().len() == 0);
        let empty = ledger_binding([1; 8], Some(""));
        assert(empty.is_none());
        let binding = ledger_binding(generation, boot);
        assert(boot.is_some() && binding.is_some() ==> binding.unwrap().0@ == generation@ && binding.unwrap().1 == boot);
    }

    pub fn check_ownership_session(revisions_equal: bool, retired: bool, exact_owner: bool, live: bool) {
        let result = ownership_session_current(true, true, true, false, true, false);
        assert(!result); // checks ownership_session_rule as ownership_session with check_ownership_session in ownership_session_contract
        let current = ownership_session_current(true, true, false, false, true, true);
        assert(current);
        let candidate = ownership_session_current(true, true, revisions_equal, retired, exact_owner, live);
        assert(candidate ==> !retired && exact_owner && live);
    }

    pub fn check_initial_generation(generation: u64) {
        let result = initial_home_generation(2);
        assert(!result); // checks initial_generation_rule as initial_generation with check_initial_generation in initial_generation_contract
        let first = initial_home_generation(1);
        assert(first);
        let initial = initial_home_generation(generation);
        assert(initial ==> generation == 1);
    }

    pub fn check_bootstrap_receipt(request: &[u8], restore: &[u8])
    {
        let digest: &[u8] = &[97u8; 64];
        assert forall|i: int| 0 <= i < 64 implies #[trigger] digest@[i] == 97 by {}
        let result = bootstrap_receipt_valid(1, false, false, digest, digest, false);
        assert(!result); // checks bootstrap_receipt_rule as bootstrap_receipt with check_bootstrap_receipt in bootstrap_receipt_contract
        let inherited = bootstrap_receipt_valid(1, false, false, digest, digest, true);
        assert(inherited);
        let receipt = bootstrap_receipt_valid(1, false, false, request, restore, true);
        assert(receipt ==> request@.len() == 64 && restore@.len() == 64);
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

    pub fn check_github_route(selector: &[u8], catalog: &[u8], service: &[u8]) {
        let result = github_route_matches(b"api-github", true, b"catalog", b"service");
        assert(result); // checks github_route_rule as github_route with check_github_route in github_route_contract
        let named_id = github_route_matches(b"catalog", true, b"catalog", b"service");
        assert(!named_id);
        let bare_service = github_route_matches(b"service", false, b"catalog", b"service");
        assert(bare_service);
        let direct = github_route_matches(selector, false, catalog, service);
        assert(direct ==> selector@.len() == catalog@.len() || selector@.len() == service@.len());
    }

    pub fn check_mutation_scope_id(id: &str)
        requires id.spec_bytes().len() == 256,
            forall|at: int| 0 <= at < 256 ==> !scope_control_at(id.spec_bytes(), at),
    {
        let result = mutation_scope_id(id);
        assert(result); // checks mutation_scope_id_rule as mutation_scope_id with check_mutation_scope_id in mutation_scope_id_contract
    }

    pub fn check_mutation_envelope(origin: u64, accepted: u64, operation: &[u8], length: usize) {
        let result = mutation_envelope(7, 7, b"", 1);
        assert(!result); // checks mutation_envelope_rule as mutation_envelope with check_mutation_envelope in mutation_envelope_contract
        let future_origin = mutation_envelope(8, 7, b"", 1);
        assert(!future_origin);
        let admitted = mutation_envelope(origin, accepted, operation, length);
        assert(admitted ==> 1 <= origin <= accepted);
        assert(admitted ==> 1 <= length <= 64 && operation@.len() == 64);
    }

    pub fn check_workspace_admission(workspace: bool, descendants: Descendants) {
        let result = workspace_admission(true, Descendants::Invalidate);
        assert(result == Some(true)); // checks workspace_admission_rule as workspace_admission with check_workspace_admission in workspace_admission_contract
        let activation = workspace_admission(true, Descendants::ActivateOnSuccess);
        assert(activation == Some(false));
        let preservation = workspace_admission(true, Descendants::Preserve);
        assert(preservation == None);
        let other = workspace_admission(false, Descendants::Invalidate);
        assert(other == None);
        let effect = workspace_admission(workspace, descendants);
        assert(effect.is_some() ==> workspace && descendants != Descendants::Preserve);
    }

    pub fn check_descendants_code(policy: Descendants) {
        let code = Descendants::Invalidate.value();
        assert(code == 1); // checks descendants_code_rule as descendants_code with check_descendants_code in descendants_code_contract
        let preserved = Descendants::Preserve.value();
        assert(preserved == 0);
        let activated = Descendants::ActivateOnSuccess.value();
        assert(activated == 2);
        let encoded = policy.value();
        assert(0 <= encoded <= 2) by { match policy { Descendants::Preserve | Descendants::Invalidate | Descendants::ActivateOnSuccess => {} } }
        assert(encoded == 1 ==> policy == Descendants::Invalidate) by { match policy { Descendants::Preserve | Descendants::Invalidate | Descendants::ActivateOnSuccess => {} } }
    }

    pub fn check_home_binding(version: u8, expected: u8, generation: u64) {
        let result = home_binding_valid((2, b"s", b"foreign"), (2, b"s", b"home"), 3, None);
        assert(!result); // checks home_binding_rule as home_binding with check_home_binding in home_binding_contract
        let same = home_binding_valid((2, b"s", b"home"), (2, b"s", b"home"), 3, None);
        assert(same);
        let valid = home_binding_valid((version, b"s", b"home"), (expected, b"s", b"home"), generation, None);
        assert(valid ==> generation > 0 && version == expected);
    }

    pub fn check_install_record_identity(version: u8, expected: u8, actual_id: &[u8], expected_id: &[u8]) {
        let result = install_record_identity((1, b"s"), (2, b"s"));
        assert(!result); // checks install_record_identity_rule as install_record_identity with check_install_record_identity in install_record_identity_contract
        let current = install_record_identity((2, b"s"), (2, b"s"));
        assert(current);
        let matching = install_record_identity((version, actual_id), (expected, expected_id));
        assert(matching ==> version == expected && actual_id@.len() == expected_id@.len());
    }

    pub fn check_install_receipt_identity(op: &[u8], hash: &[u8], count: usize, expected: usize) {
        let result = install_receipt_identity((b"op", b"hash", 2), (b"op", b"hash", 1));
        assert(!result); // checks install_receipt_identity_rule as install_receipt_identity with check_install_receipt_identity in install_receipt_identity_contract
        let matching = install_receipt_identity((b"op", b"hash", 1), (b"op", b"hash", 1));
        assert(matching);
        let valid = install_receipt_identity((op, hash, count), (b"op", b"hash", expected));
        assert(valid ==> count == expected && op@.len() == 2 && hash@.len() == 4);
    }

    pub fn check_admission_fence_present(accepted: u64) {
        let result = admission_fence_present(1);
        assert(result); // checks admission_fence_present_rule as admission_fence_present with check_admission_fence_present in admission_fence_present_contract
        let absent = admission_fence_present(0);
        assert(!absent);
        let present = admission_fence_present(accepted);
        assert(present == (accepted > 0));
    }

    pub fn check_admission_fence(accepted: u64, scoped: u64, history: Option<u64>) {
        let result = admission_fence_refusal(2, 3, Some(5));
        assert(result == Some(3)); // checks admission_fence_rule as admission_fence with check_admission_fence in admission_fence_contract
        let historical = admission_fence_refusal(3, 3, Some(5));
        assert(historical == Some(5));
        let admitted = admission_fence_refusal(5, 3, Some(5));
        assert(admitted == None);
        let refusal = admission_fence_refusal(accepted, scoped, history);
        assert(accepted < scoped ==> refusal == Some(scoped));
        assert(refusal.is_none() ==> accepted >= scoped);
    }

    pub fn check_receiver_reserve(candidate: ReceiverUpdate, failure: u8, held: Result<(), u8>) {
        let item = receiver_update("scope", "op", (b"g", Some("b")), 1).unwrap();
        let denied = reserve_receiver(item, Err(9u8));
        assert(denied == Err(9u8)); // checks receiver_reserve_rule as receiver_reserve with check_receiver_reserve in receiver_reserve_contract
        let reset = receiver_update("scope", "op", (b"g", Some("b")), 3).unwrap();
        let accepted = reserve_receiver(reset, Ok::<(), u8>(()));
        assert(match accepted { Ok(update) => update.state == 0, Err(_) => false });
        let row = receiver_update("scope", "op", (b"g", None), 0).unwrap();
        let unavailable = reserve_receiver(row, Err(failure));
        assert(unavailable == Err(failure));
        let ghost key = candidate.operation;
        let ghost boot = candidate.boot_id;
        let grant = reserve_receiver(candidate, held);
        if let Ok(row) = grant { assert(held.is_ok() && row.operation == key && row.boot_id == boot); }
    }

    pub fn check_parent_barriers(name: &str, rank: i64, scope: LedgerScope, held: bool) {
        let none = parent_barriers(LedgerScope::Sandbox, None, None);
        assert(none == ParentRead::Ready(0, 0));
        let missing = parent_barriers(LedgerScope::Credential, Some(None), None);
        assert(missing == ParentRead::Ready(0, 0));
        let sandbox = parent_barriers(LedgerScope::Workspace, Some(Some((5, false))), None);
        assert(sandbox == ParentRead::Ready(5, 0));
        let blocked = parent_barriers(LedgerScope::AgentSlot("main"), Some(Some((5, true))), None);
        assert(blocked == ParentRead::Superseded); // checks parent_barriers_rule as parent_barriers with check_parent_barriers in parent_barriers_contract
        let pair = parent_barriers(LedgerScope::AgentSlot("main"), Some(Some((2, false))), Some(Some((9, false))));
        assert(pair == ParentRead::Ready(2, 9));
        let next = parent_barriers(LedgerScope::AgentSlot(name), Some(Some((rank, false))), None);
        assert(next == ParentRead::Workspace(name));
        let projected = parent_barriers(scope, Some(Some((rank, held))), Some(None));
        assert(scope != LedgerScope::Sandbox && held ==> projected == ParentRead::Superseded);
        assert(!held && scope != LedgerScope::Sandbox ==> projected == ParentRead::Ready(rank, 0));
    }

    pub fn check_receipt_admission(origin: u64, horizon: u64, fresh: bool, descendants: Descendants) {
        let evicted = receipt_admission(true, 5, Some(5), Descendants::Invalidate);
        assert(evicted.is_none()); // checks receipt_admission_rule as receipt_admission with check_receipt_admission in receipt_admission_contract
        let newer = receipt_admission(true, 6, Some(5), Descendants::Invalidate);
        assert(newer == Some((1, 1)));
        let retained = receipt_admission(false, 5, Some(5), Descendants::Invalidate);
        assert(retained == Some((0, 0)));
        let plan = receipt_admission(fresh, origin, Some(horizon), descendants);
        assert(fresh && origin <= horizon ==> plan.is_none());
        assert(!fresh ==> plan == Some((0, 0)));
        assert(plan.is_some() && plan.unwrap().1 != 0 ==> fresh && descendants == Descendants::Invalidate);
    }

    pub fn check_install_dispatch(event: InstallEvent, phase: InstallPhase, same: bool) {
        let retry = install_dispatch(InstallEvent::Execution(Err(true)));
        assert(retry == InstallAction::WriteIndeterminate); // checks install_dispatch_rule as install_dispatch with check_install_dispatch in install_dispatch_contract
        let lost = install_dispatch(InstallEvent::Admission(false));
        assert(lost == InstallAction::Replay);
        let accepted = install_dispatch(InstallEvent::Admission(true));
        assert(accepted == InstallAction::Execute);
        let wrong = install_dispatch(InstallEvent::Replay(InstallPhase::Completed, false));
        assert(wrong == InstallAction::Mismatch);
        let chosen = install_dispatch(event);
        assert(chosen == InstallAction::Execute ==> event == InstallEvent::Admission(true));
        let replay = install_dispatch(InstallEvent::Replay(phase, same));
        assert(replay == InstallAction::ReturnReceipt ==> same && phase == InstallPhase::Completed);
        assert(phase == InstallPhase::Inherited ==> replay == InstallAction::ModeConflict);
    }

    pub fn check_install_record(identity: bool, phase: InstallPhase, request: bool, receipt: bool, failure: bool) {
        let wrong = install_record_refusal(true, InstallPhase::Completed, true, false, true);
        assert(wrong == Some(InstallCorruption::Receipt)); // checks install_record_rule as install_record with check_install_record in install_record_contract
        let complete = install_record_refusal(true, InstallPhase::Completed, true, true, false);
        match complete {
            Some(InstallCorruption::Identity) => assert(false),
            Some(InstallCorruption::Request) => assert(false),
            Some(InstallCorruption::Receipt) => assert(false),
            Some(InstallCorruption::Failure) => assert(false),
            Some(InstallCorruption::Inherited) => assert(false),
            None => {},
        }
        assert(complete.is_none());
        let refused = install_record_refusal(identity, phase, request, receipt, failure);
        assert(!identity ==> refused == Some(InstallCorruption::Identity));
        assert(refused.is_none() && phase == InstallPhase::Failed ==> request && failure);
        assert(refused.is_none() && phase == InstallPhase::Completed ==> request && receipt);
    }

    pub fn check_command_limits(timeout: u64, total: u64, output: u32) {
        let invalid = command_limits(5, 4, 0);
        assert(invalid == Some(LimitRefusal::Total)); // checks command_limits_rule as command_limits with check_command_limits in command_limits_contract
        let valid = command_limits(600, 600, 32768);
        assert(valid.is_none());
        let ordered = command_limits(timeout, total, output);
        assert(ordered.is_none() ==> 1 <= timeout <= 600 && timeout <= total <= 1800 && 1 <= output <= 32768);
        assert(timeout == 0 ==> ordered == Some(LimitRefusal::Timeout));
    }

    pub fn check_install_input(length: usize, blank: bool, control: bool, digest: bool) {
        let overlapping = install_input(257, false, false, false);
        assert(overlapping == InstallInput::Operation); // checks install_input_rule as install_input with check_install_input in install_input_contract
        let valid = install_input(256, false, false, true);
        assert(valid == InstallInput::CheckBounds);
        let outcome = install_input(length, blank, control, digest);
        assert(outcome == InstallInput::CheckBounds ==> length <= 256 && !blank && !control && digest);
        assert(blank || control ==> outcome == InstallInput::Operation);
    }

    pub fn check_command_batch(commands: &[&[u8]]) {
        let empty: &[u8] = &[];
        let nul: &[u8] = &[0u8];
        let valid: &[u8] = &[43u8];
        let examples: &[&[u8]] = &[valid, nul, empty];
        let result = command_batch(examples);
        assert(result == Some(CommandRefusal::At(1))); // checks command_batch_rule as command_batch with check_command_batch in command_batch_contract
        let allowed = command_batch(&[valid]);
        assert(allowed.is_none());
        let refusal = command_batch(commands);
        assert(commands@.len() > 64 ==> refusal == Some(CommandRefusal::TooMany));
        if let Some(CommandRefusal::At(index)) = refusal {
            assert(index < commands@.len() <= 64);
        }
    }

    pub fn check_file_security(before: FileSecurity, after: FileSecurity) {
        let original = FileSecurity { device: 1, inode: 2, uid: 3, gid: 4, mode: 0o600 };
        let other = FileSecurity { device: 1, inode: 3, uid: 3, gid: 4, mode: 0o600 };
        let replaced = same_file_security(original, other);
        assert(!replaced); // checks file_security_rule as file_security with check_file_security in file_security_contract
        let intact = same_file_security(original, original);
        assert(intact);
        let equal = same_file_security(before, after);
        assert(equal <==> before.device == after.device && before.inode == after.inode
            && before.uid == after.uid && before.gid == after.gid && before.mode == after.mode);
    }

    pub fn check_file_observation(before: FileObservation, after: FileObservation) {
        let security = FileSecurity { device: 1, inode: 2, uid: 3, gid: 4, mode: 0o600 };
        let original = FileObservation { security, links: 1, size: 5, modified: (3, 10), changed: (5, 20) };
        let update = FileObservation { security, links: 1, size: 5, modified: (3, 10), changed: (5, 21) };
        let changed = same_file_observation(original, update);
        assert(!changed); // checks file_observation_rule as file_observation with check_file_observation in file_observation_contract
        let intact = same_file_observation(original, original);
        assert(intact);
        let matching = same_file_observation(before, after);
        assert(matching ==> before.security.inode == after.security.inode
            && before.links == after.links && before.size == after.size
            && before.modified == after.modified && before.changed == after.changed);
    }

    pub fn check_acl_absence(size: isize, errno: Option<i32>, enodata: i32) {
        let refused = acl_absent(-1, Some(13), 61);
        assert(!refused); // checks acl_absence_rule as acl_absence with check_acl_absence in acl_absence_contract
        let absent = acl_absent(-1, Some(61), 61);
        assert(absent);
        let result = acl_absent(size, errno, enodata);
        assert(result <==> size < 0 && errno == Some(enodata));
    }

    pub fn check_journal_replay(id: &[u8], digest: &[u8], bound: &[u8], same: bool) {
        let stored = JournalKey::Mutation(b"id",b"h",b"p");
        let exact = journal_replay(stored,stored,true);
        assert(exact);
        let payload: &[u8] = b"p";
        let changed_payload: &[u8] = b"xx";
        let stale = journal_replay(JournalKey::Mutation(b"id", b"h", payload),
            JournalKey::Mutation(b"id", b"h", changed_payload), true);
        assert(!stale); // checks journal_replay_rule as journal_replay with check_journal_replay in journal_replay_contract
        let replay = journal_replay(JournalKey::Workspace(id,digest,b"home",b"owner",b"setup"),
            JournalKey::Workspace(bound,digest,b"home",b"owner",b"setup"),same);
        assert(replay ==> same && id@.len() == bound@.len());
        assert forall|i: int| replay && 0 <= i < id@.len() implies #[trigger] id@[i] == bound@[i] by {
            assert(id@[0 + i] == bound@[i]);
        }
        let before: &[u8] = &[120u8;1];
        let after: &[u8] = &[121u8;1];
        let rendered = journal_replay(JournalKey::Mutation(id,digest,before),JournalKey::Mutation(id,digest,after),true);
        assert forall|i:int| rendered && 0 <= i < before@.len() implies #[trigger] before@[i] == after@[i] by {
            assert(before@[0+i] == after@[i]);
        }
        assert(before@[0] == 120 && after@[0] == 121);
        assert(!rendered);
        let changed = journal_replay(JournalKey::Workspace(id,digest,b"home",b"owner",b"setup"),
            JournalKey::Workspace(id,digest,b"home",b"owner",b"remove"),true);
        assert(!changed);
    }

    pub fn check_worktree_identity(valid: bool, op: &[u8], key: &[u8]) {
        let add: &[u8] = b"one";
        let remove: &[u8] = b"none";
        let wrong = worktree_identity(true, add, remove);
        assert(!wrong); // checks worktree_identity_rule as worktree_identity with check_worktree_identity in worktree_identity_contract
        let same = worktree_identity(true, b"add", b"add");
        assert(same);
        let add_key: &[u8] = &[97u8; 1];
        let remove_key: &[u8] = &[98u8; 1];
        let altered = worktree_identity(true,add_key,remove_key);
        assert forall|i:int| altered && 0 <= i < add_key@.len() implies #[trigger] add_key@[i] == remove_key@[i] by {
            assert(add_key@[0+i] == remove_key@[i]);
        }
        assert(add_key@[0] == 97 && remove_key@[0] == 98);
        assert(!altered);
        let ok = worktree_identity(valid, op, key);
        assert(ok ==> valid && op@.len() == key@.len() <= 256);
        assert forall|j: int| ok && 0 <= j < op@.len() implies #[trigger] op@[j] == key@[j] by {
            assert(op@[0 + j] == key@[j]);
        }
    }

    pub fn check_journal_shape(status: JournalStatus, receipt: bool, failure: bool) {
        let malformed = journal_shape(JournalStatus::Failed, true, true);
        assert(malformed != JournalShape::ValidateFailure); // checks journal_shape_rule as journal_shape with check_journal_shape in journal_shape_contract
        assert(malformed != JournalShape::Valid);
        assert(malformed != JournalShape::MissingFailure);
        assert(malformed != JournalShape::ValidateIndeterminate);
        assert(malformed == JournalShape::Invalid);
        let complete = journal_shape(JournalStatus::Completed, true, false);
        assert(complete == JournalShape::Valid);
        let result = journal_shape(status, receipt, failure);
        assert(receipt ==> result != JournalShape::ValidateIndeterminate);
        assert(result == JournalShape::Valid ==> !failure);
    }

    pub fn check_journal_failure(code: &[u8], detail: &str, retryable: bool, expected: Option<&[u8]>) {
        proof { reveal_strlit("x"); }
        let wrong = journal_failure(b"a", "x", false, Some(b"xx"));
        assert(!wrong); // checks journal_failure_rule as journal_failure with check_journal_failure in journal_failure_contract
        let good: &[u8] = &[97u8; 1];
        assert forall|i:int| 0 <= i < 1 implies #[trigger] good@[i] == 97 by {}
        assert("x"@.len() == 1 && "x"@[0] == 'x');
        let correct = journal_failure(good, "x", false, Some(good));
        assert(correct);
        let result = journal_failure(code, detail, retryable, expected);
        assert(result ==> !retryable && 1 <= code@.len() <= 128 && 1 <= detail@.len() <= 1024);
    }

    pub fn check_workspace_identity(workspace: &[u8], kind: &[u8], op: &[u8], expected: &[u8], credentials: &[u8], digest: &[u8]) {
        let good: &[u8] = &[97u8; 64];
        assert forall|i: int| 0 <= i < 64 implies #[trigger] good@[i] == 97 by {}
        let bad = workspace_identity(b"w",b"remove",b"alias",b"remove",b"alias",good);
        assert(!bad); // checks workspace_identity_rule as workspace_identity with check_workspace_identity in workspace_identity_contract
        let ws: &[u8] = &[119u8;1];
        let setup: &[u8] = b"setup";
        let credential: &[u8] = &[97u8; 1];
        assert forall|j: int| 0 <= j < ws@.len() implies #[trigger] ws@[j] == 119 by {}
        assert(setup@.len() == 5);
        assert forall|j: int| 0 <= j < 5 implies #[trigger] setup@[0+j] == b"setup"@[j] by {}
        let alias = workspace_identity(ws,setup,credential,setup,credential,good);
        assert(alias);
        let valid = workspace_identity(workspace, kind, op, expected, credentials, digest);
        assert(valid ==> 1 <= workspace@.len() <= 128 && digest@.len() == 64);
        assert(valid && op@.len() != expected@.len() ==> kind@.len() == 5 && op@.len() == credentials@.len());
    }

    pub fn check_journal_code(op: JournalOperation) {
        let code = indeterminate_journal_code(JournalOperation::WorkspaceSetup);
        assert(code@ == "workspace_setup_outcome_unknown"@); // checks journal_code_rule as journal_code with check_journal_code in journal_code_contract
        assert(code@ != "workspace_prepare_outcome_unknown"@);
        let open = indeterminate_journal_code(JournalOperation::AgentOpen);
        assert(open@ == "agent_open_outcome_unknown"@);
        let chosen = indeterminate_journal_code(op);
        assert(chosen@ == "workspace_remove_outcome_unknown"@ ==> op == JournalOperation::WorkspaceRemove);
    }

    pub fn check_journal_subject(same: bool, first: &[u8], last: &[u8], accepted: bool) {
        let altered = journal_subject(true, Some((b"digest",true)), Some((b"digest",false)));
        assert(!altered); // checks journal_subject_rule as journal_subject with check_journal_subject in journal_subject_contract
        let allowed = journal_subject(false, Some((b"digest",true)), Some((b"digest",true)));
        assert(allowed);
        let regular = journal_subject(same, None, None);
        assert(regular == same);
        let checked = journal_subject(same, Some((first, true)), Some((last, accepted)));
        assert(checked ==> accepted && first@.len() == last@.len());
        assert forall|j: int| checked && 0 <= j < first@.len() implies #[trigger] first@[j] == last@[j] by {
            assert(first@[0 + j] == last@[j]);
        }
    }

    pub fn check_journal_outcome(status: JournalStatus, evidence: u64) {
        let unknown = journal_outcome(JournalStatus::Indeterminate, 19u64);
        assert(unknown == JournalOutcome::ReturnIndeterminate(19)); // checks journal_outcome_rule as journal_outcome with check_journal_outcome in journal_outcome_contract
        let passed = journal_outcome(JournalStatus::Completed, 8u64);
        assert(passed == JournalOutcome::ReturnReceipt(8));
        let result = journal_outcome(status, evidence);
        match result {
            JournalOutcome::Resume(row) => assert(row == evidence && status == JournalStatus::Started),
            JournalOutcome::ReturnReceipt(row) => assert(row == evidence && status == JournalStatus::Completed),
            JournalOutcome::ReturnFailure(row) => assert(row == evidence && status == JournalStatus::Failed),
            JournalOutcome::ReturnIndeterminate(row) => assert(row == evidence && status == JournalStatus::Indeterminate),
        }
    }

    pub fn check_workspace_operation(kind: &[u8]) {
        let chosen = workspace_operation(b"setup");
        assert(chosen == Some(JournalOperation::WorkspaceSetup)); // checks workspace_operation_rule as workspace_operation with check_workspace_operation in workspace_operation_contract
        let code = indeterminate_journal_code(chosen.unwrap());
        assert(code@ == "workspace_setup_outcome_unknown"@);
        let unknown = workspace_operation(b"unrecognized");
        assert(unknown.is_none());
        let result = workspace_operation(kind);
        assert(result == Some(JournalOperation::WorkspaceRemove) ==> kind@.len() == 6);
        assert(result == Some(JournalOperation::WorkspaceSetup) ==> kind@.len() == 5);
        assert(result.is_some() ==> kind@.len() == 5 || kind@.len() == 6 || kind@.len() == 7);
    }

    pub fn check_journal_owner(disk: &[u8], target: &[u8], bound: bool) {
        let other = journal_owner(b"home", b"home2", true);
        assert(!other); // checks journal_owner_rule as journal_owner with check_journal_owner in journal_owner_contract
        let owned = journal_owner(b"home", b"home", true);
        assert(owned);
        let result = journal_owner(disk, target, bound);
        assert(result ==> bound && disk@.len() == target@.len());
        assert forall|i:int| result && 0 <= i < disk@.len() implies #[trigger] disk@[i] == target@[i] by {
            assert(disk@[0+i] == target@[i]);
        }
    }

    pub fn check_mutation_header(id: &[u8], request: &[u8], payload: &[u8]) {
        let good: &[u8] = &[97u8; 64];
        assert forall|i: int| 0 <= i < 64 implies #[trigger] good@[i] == 97 by {}
        let malformed = mutation_header(b"id",good,b"short");
        assert(!malformed); // checks mutation_header_rule as mutation_header with check_mutation_header in mutation_header_contract
        let recorded = mutation_header(b"id",good,good);
        assert(recorded);
        let admitted = mutation_header(id,request,payload);
        assert(admitted ==> id@.len() <= 256 && request@.len() == 64 && payload@.len() == 64);
    }

    pub fn check_journal_binding(version: u32, supported: u32, last: Option<u64>, active: Option<u64>) {
        let stale = journal_binding(1, 1, Some(10), Some(11));
        assert(stale == Some(JournalMismatch::Generation)); // checks journal_binding_rule as journal_binding with check_journal_binding in journal_binding_contract
        let stable = journal_binding(1, 1, None, None);
        assert(stable.is_none());
        let validated = journal_binding(version, supported, last, active);
        assert(validated.is_none() ==> version == supported && last == active);
        assert(version != supported ==> validated == Some(JournalMismatch::Version));
    }

    pub fn check_worktree_binding(op: &[u8], expected: &[u8], wire: bool, base: Option<bool>) {
        let a: &[u8] = &[97u8;64];
        let b: &[u8] = &[98u8;64];
        let changed = worktree_binding(op,op,a,b,(true,true),None,true);
        assert(a@[0] == 97 && b@[0] == 98);
        let bad = worktree_binding(b"add",b"add",a,b,(true,true),Some(true),true);
        assert forall|i:int| bad && 0 <= i < a@.len() implies #[trigger] a@[i] == b@[i] by {
            assert(a@[0+i] == b@[i]); // checks worktree_binding_rule as worktree_binding with check_worktree_binding in worktree_binding_contract
        }
        assert(!bad);
        assert(!changed);
        let ok = worktree_binding(b"remove",b"remove",a,a,(true,true),None,true);
        assert(ok);
        let accepted = worktree_binding(op,expected,a,a,(true,true),base,wire);
        assert(accepted ==> wire && base != Some(false) && op@.len() == expected@.len());
    }

    pub fn check_mutation_binding(op: &[u8], req: &[u8], payload: &[u8], valid: bool) {
        let a: &[u8] = &[97u8;64];
        let b: &[u8] = &[98u8;64];
        assert(a@[0] == 97 && b@[0] == 98);
        let bad = mutation_binding(b"id",a,b,AgentEvidence::Close(true,true,true));
        assert forall|i:int| bad && 0 <= i < b@.len() implies #[trigger] b@[i] == a@[i] by {
            assert(b@[0+i] == a@[i]); // checks mutation_binding_rule as mutation_binding with check_mutation_binding in mutation_binding_contract
        }
        assert(!bad);
        let open = mutation_binding(b"id",a,b,AgentEvidence::Open(true,true,true,true));
        assert(open);
        let skill = mutation_binding(op,req,payload,AgentEvidence::Skill(op,req,valid));
        assert(skill ==> valid && payload@.len() == req@.len());
    }

    pub fn check_receipt_binding(op: &[u8], digest: &[u8], subject: &[u8], target: &[u8]) {
        let a: &[u8] = &[97u8;64];
        let b: &[u8] = &[98u8;64];
        assert(a@[0] == 97 && b@[0] == 98);
        let wrong = receipt_binding((b"id",a,b"user"),(b"id",b,b"user"),ReceiptEvidence::TargetOnly);
        assert forall|i:int| wrong && 0 <= i < a@.len() implies #[trigger] a@[i] == b@[i] by {
            assert(a@[0+i] == b@[i]); // checks receipt_binding_rule as receipt_binding with check_receipt_binding in receipt_binding_contract
        }
        assert(!wrong);
        let same = receipt_binding((b"id",a,b"user"),(b"id",a,b"user"),ReceiptEvidence::AgentHome(true));
        assert(same);
        let ok = receipt_binding((op,digest,subject),(op,digest,target),ReceiptEvidence::TargetOnly);
        assert(ok ==> subject@.len() == target@.len());
        let unexpected = receipt_binding((op,digest,subject),(op,digest,subject),ReceiptEvidence::AgentOpen { cwd:(op,op),home:(op,op),conversation:Some(op) });
        assert(!unexpected);
    }

    pub fn check_workspace_receipt(op: &[u8], req: &[u8], ws: &[u8], value: &[u8], path: bool) {
        let key = (op,req,ws);
        let good: &[u8] = &[97u8;40];
        assert forall|i:int| 0 <= i < 40 implies #[trigger] good@[i] == 97 by {}
        let missing = workspace_receipt((b"op",b"d",b"ws"),(b"op",b"d",b"ws"),(b"x",b"x"),true,good,SourceCommit::Snapshot,None);
        assert(!missing); // checks workspace_receipt_rule as workspace_receipt with check_workspace_receipt in workspace_receipt_contract
        let ok = workspace_receipt((b"op",b"d",b"ws"),(b"op",b"d",b"ws"),(b"x",b"x"),true,good,SourceCommit::Absent,None);
        assert(ok);
        let accepted = workspace_receipt(key,key,(ws,ws),path,value,SourceCommit::Absent,None);
        assert(accepted ==> path && (value@.len() == 40 || value@.len() == 64));
    }

    pub fn check_setup_receipts(rows: &[SetupCommand], count: usize, op: &[u8], req: &[u8], ws: &[u8]) {
        let digest: &[u8] = &[97u8;64];
        assert forall|i:int| 0 <= i < 64 implies #[trigger] digest@[i] == 97 by {}
        let bad: &[SetupCommand] = &[SetupCommand { index:0, exit_code:1, stdout:digest, stderr:digest }];
        let failed = setup_receipts((b"id",b"h",b"ws"),(b"id",b"h",b"ws"),1,bad);
        assert(!failed); // checks setup_receipts_rule as setup_receipts with check_setup_receipts in setup_receipts_contract
        let good: &[SetupCommand] = &[SetupCommand { index:0, exit_code:0, stdout:digest, stderr:digest }];
        let ok = setup_receipts((b"id",b"h",b"ws"),(b"id",b"h",b"ws"),1,good);
        assert(ok);
        let accepted = setup_receipts((op,req,ws),(op,req,ws),count,rows);
        assert(accepted ==> rows@.len() == count);
        assert forall|i:int| accepted && 0 <= i < count implies #[trigger] rows@[i].exit_code == 0 by {}
    }

    pub fn check_staging_key(op: &[u8], saved: &[u8], requested: &[u8]) {
        let changed = staging_key((b"op",b"old"),(b"op",b"next"));
        assert(!changed); // checks staging_key_rule as staging_key with check_staging_key in staging_key_contract
        let ok = staging_key((b"op",b"h"),(b"op",b"h"));
        assert(ok);
        let bound = staging_key((op,saved),(op,requested));
        assert forall|i:int| bound && 0 <= i < saved@.len() implies #[trigger] saved@[i] == requested@[i] by {
            assert(saved@[0+i] == requested@[i]);
        }
        assert(bound ==> saved@.len() == requested@.len());
    }

    pub fn check_legacy_isolation(dev:u64, ino:u64, id:&[u8], hash:&[u8], size:usize, evidence:DiscardState) {
        let wrong = legacy_isolation(DiscardState::Isolated((7,8)),(7,9),32,(b"id",b"h"),(b"id",b"h"),(b"id",b"h"),None);
        assert(!wrong); // checks legacy_isolation_rule as legacy_isolation with check_legacy_isolation in legacy_isolation_contract
        let old = legacy_isolation(DiscardState::Isolated((7,9)),(7,9),32,(b"id",b"h"),(b"id",b"h"),(b"id",b"h"),None);
        assert(old);
        let key = (id,hash);
        let allowed = legacy_isolation(evidence,(dev,ino),size,key,key,key,None);
        assert(allowed ==> size == 32 && evidence == DiscardState::Isolated((dev,ino)));
    }

    pub fn check_discard_join(dev:u64, ino:u64, running:bool, started:bool) {
        let unsafe_stage = Some(StageObservation { identity:(3,5), cloned:true, setup_running:true });
        let busy = discard_join(DiscardState::Unmarked,unsafe_stage,true,false,true,true);
        assert(busy == JoinDecision::RequireJoin); // checks discard_join_rule as discard_join with check_discard_join in discard_join_contract
        let idle = discard_join(DiscardState::Unmarked,None,false,false,true,false);
        assert(idle == JoinDecision::NoWriter);
        let checkpoint = Some(StageObservation { identity:(dev,ino), cloned:true, setup_running:running });
        let action = discard_join(DiscardState::Unmarked,checkpoint,true,started,true,false);
        assert(running || started ==> action == JoinDecision::RequireJoin);
        assert(!running && !started ==> action == JoinDecision::VerifyCheckout((dev,ino)));
        let legacy = discard_join(DiscardState::Legacy,checkpoint,false,false,false,false);
        assert(legacy == JoinDecision::VerifyLegacyTrash((dev,ino)));
    }

    pub fn check_discard_plan(dev:u64, ino:u64, observed:bool, witness:Option<(u64,u64)>) {
        let returned = discard_plan(DiscardState::Isolated((7,9)),true,None);
        assert(returned == DiscardPlan::Reappeared); // checks discard_plan_rule as discard_plan with check_discard_plan in discard_plan_contract
        let held = discard_plan(DiscardState::Isolated((7,9)),false,None);
        assert(held == DiscardPlan::Release((7,9)));
        let resume = discard_plan(DiscardState::Pending((dev,ino)),observed,witness);
        assert(resume == DiscardPlan::Resume((dev,ino)));
        let clean = discard_plan(DiscardState::Unmarked,observed,witness);
        assert(clean == DiscardPlan::MarkAbsent ==> !observed && witness.is_none());
    }

    pub fn check_discard_preflight(dev:u64,ino:u64,tracking:bool,empty:bool,started:Option<bool>,saved:Option<(u64,u64)>) {
        let swapped = discard_preflight(DiscardState::Pending((1,2)),Some((1,3)),None,false,false);
        assert(swapped == Preparation::IdentityConflict); // checks discard_preflight_rule as discard_preflight with check_discard_preflight in discard_preflight_contract
        let clean = discard_preflight(DiscardState::Unmarked,None,Some(false),true,false);
        assert(clean == Preparation::ClearUnrecorded);
        let decision = discard_preflight(DiscardState::Unmarked,saved,started,tracking,empty);
        assert(decision == Preparation::ClearUnrecorded ==> saved.is_none() && started == Some(false) && (tracking || empty));
        let exact = discard_preflight(DiscardState::Isolated((dev,ino)),saved,started,tracking,empty);
        assert(saved.is_some() && saved != Some((dev,ino)) ==> exact == Preparation::IdentityConflict);
        assert(saved.is_none() ==> exact == Preparation::Verify(Some((dev,ino))));
    }

    pub fn check_discard_absence(state:DiscardState, exists:bool, checkpoint:bool, started:Option<bool>) {
        let conflict = discard_absence(DiscardState::Absent,true,false,None);
        assert(conflict == Absence::Conflict); // checks discard_absence_rule as discard_absence with check_discard_absence in discard_absence_contract
        let ok = discard_absence(DiscardState::Unmarked,false,false,Some(false));
        assert(ok == Absence::Consistent);
        let result = discard_absence(state,checkpoint,exists,started);
        assert(result == Absence::ReadSetupMarker ==> !exists && started.is_none());
        assert(result == Absence::Conflict ==> !exists && (checkpoint || started == Some(true)));
    }

    pub fn check_writer_file(size:u64, file:bool) {
        let data = writer_file(WriterFile::Lock,true,1);
        assert(!data); // checks writer_file_rule as writer_file with check_writer_file in writer_file_contract
        let max = writer_file(WriterFile::Record,true,4096);
        assert(max);
        let lock = writer_file(WriterFile::Lock,file,size);
        let record = writer_file(WriterFile::Record,file,size);
        assert(lock <==> file && size == 0);
        assert(record ==> file && size <= 4096);
    }

    pub fn check_writer_claim(previous:u64, incoming:u64, owner:&[u8], home:&[u8], boot:&[u8]) {
        let newer = RemovalWriter { sandbox:b"s", home:b"h", generation:4, boot:b"old" };
        let stale = RemovalWriter { sandbox:b"s", home:b"h", generation:3, boot:b"new" };
        let rollback = writer_claim(Some(newer),stale);
        assert(!rollback); // checks writer_claim_rule as writer_claim with check_writer_claim in writer_claim_contract
        let replacement = RemovalWriter { sandbox:b"s", home:b"h", generation:4, boot:b"new" };
        let ok = writer_claim(Some(newer),replacement);
        assert(ok);
        let old = RemovalWriter { sandbox:owner,home,generation:previous,boot };
        let next = RemovalWriter { sandbox:owner,home,generation:incoming,boot:b"" };
        let changed = writer_claim(Some(old),next);
        assert(changed <==> previous <= incoming);
        let first = writer_claim(None,next);
        assert(first);
    }

    pub fn check_writer_guard(version:u64, sandbox:&[u8], home:&[u8], boot:&[u8], current:RemovalWriter) {
        let prior = RemovalWriter { sandbox:b"s",home:b"h",generation:3,boot:b"old" };
        let next = RemovalWriter { sandbox:b"s",home:b"h",generation:3,boot:b"replacement" };
        let stale = writer_guard(Some(prior),next);
        assert(!stale); // checks writer_guard_rule as writer_guard with check_writer_guard in writer_guard_contract
        let active = writer_guard(Some(next),next);
        assert(active);
        let saved = RemovalWriter { sandbox,home,generation:version,boot };
        let admitted = writer_guard(Some(saved),current);
        assert(admitted ==> current.generation == version && current.boot@.len() == boot@.len());
        let missing = writer_guard(None,current);
        assert(!missing);
    }

    pub fn check_slot_binding(id:&[u8], name:&[u8], stored:&[u8]) {
        let moved = slot_binding((b"id",b"x"),(b"id",b"next"));
        assert(moved.is_none()); // checks slot_binding_rule as slot_binding with check_slot_binding in slot_binding_contract
        let same = slot_binding((b"id",b"dir"),(b"id",b"dir"));
        assert(same == Some(true));
        let observed = slot_binding((id,stored),(id,name));
        assert(observed != Some(false));
        assert(observed == Some(true) ==> stored@.len() == name@.len());
        let foreign = slot_binding((b"other",b"path"),(b"id",b"path"));
        assert(foreign == Some(false));
    }

    pub fn check_removal_scope(later:bool, active:bool) {
        let first = removal_scope(true,false);
        assert(first.is_none()); // checks removal_scope_rule as removal_scope with check_removal_scope in removal_scope_contract
        let prior = removal_scope(true,true);
        assert(prior == Some(RemovalScope::ReplayPredecessor));
        let scope = removal_scope(later,active);
        assert(scope.is_some() <==> !later || active);
        assert(scope == Some(RemovalScope::CheckLiveName) <==> !later);
    }

    pub fn check_visible_child(binding:Option<bool>, here:bool, asked:bool, scope:RemovalScope) {
        let unknown = visible_child(None,true,false,RemovalScope::ReplayPredecessor);
        assert(!unknown); // checks visible_child_rule as visible_child with check_visible_child in visible_child_contract
        let unrelated = visible_child(Some(false),true,false,RemovalScope::ReplayPredecessor);
        assert(unrelated);
        let accepted = visible_child(binding,here,asked,scope);
        assert(accepted && asked ==> here && binding == Some(true));
        assert(accepted && here && !asked ==> binding == Some(false) && scope == RemovalScope::ReplayPredecessor);
    }

    pub fn check_inventory_complete(rows:&[InventoryRow], i:usize) {
        let omitted = inventory_complete(&[InventoryRow{ binding:Some(true),requested:false,absent:false }]);
        assert(!omitted); // checks inventory_complete_rule as inventory_complete with check_inventory_complete in inventory_complete_contract
        let clean = inventory_complete(&[InventoryRow{binding:None,requested:true,absent:true}]);
        assert(clean);
        let valid = inventory_complete(rows);
        if i < rows.len() {
            let item = rows[i];
            assert(valid && item.requested ==> item.binding == Some(true) || item.absent);
            assert(valid && item.binding == Some(false) ==> !item.requested);
        }
    }

    pub fn check_removal_inventory(requested:usize, pending:usize, pairs:&[(&[u8],&[u8])]) {
        let truncated = removal_inventory(1,2,&[(b"a",b"a")]);
        assert(!truncated); // checks removal_inventory_rule as removal_inventory with check_removal_inventory in removal_inventory_contract
        let equal = removal_inventory(1,1,&[(b"a",b"a")]);
        assert(equal);
        let admitted = removal_inventory(requested,pending,pairs);
        assert(admitted ==> requested == pending && requested == pairs@.len());
        if admitted && requested > 0 {
            assert(pairs@[0].0@.len() == pairs@[0].1@.len());
        }
    }

    pub fn check_stop_evidence(op:&[u8],slot:&[u8],left:u32,outstanding:bool) {
        let running = stop_evidence((b"id",b"a"),true,Some((b"id",b"a",1)));
        assert(!running); // checks stop_evidence_rule as stop_evidence with check_stop_evidence in stop_evidence_contract
        let stopped = stop_evidence((b"id",b"a"),true,Some((b"id",b"a",0)));
        assert(stopped);
        let consumed = stop_evidence((op,slot),outstanding,Some((op,slot,left)));
        assert(consumed <==> outstanding && left == 0);
        let absent = stop_evidence((op,slot),outstanding,None);
        assert(absent == outstanding);
    }

    pub fn check_children_joined(count:usize) {
        let last = children_joined(1);
        assert(!last); // checks children_joined_rule as children_joined with check_children_joined in children_joined_contract
        let complete = children_joined(0);
        assert(complete);
        let ok = children_joined(count);
        assert(ok <==> count == 0);
    }

    pub fn check_trash_identity(device:u64,inode:u64,seen:(u64,u64),directory:bool) {
        let changed = trash_identity((4,7),true,(4,8));
        assert(!changed); // checks trash_identity_rule as trash_identity with check_trash_identity in trash_identity_contract
        let same = trash_identity((4,7),true,(4,7));
        assert(same);
        let owned = trash_identity((device,inode),directory,seen);
        assert(owned ==> directory && seen.0 == device && seen.1 == inode);
    }

    pub fn check_session_root(pid: i32, saved: u64, start: u64, session: i32, group: i32, state: char) {
        let reused = session_root(5, 9, 10, 5, 5, 'S');
        assert(!reused); // checks session_root_rule as session_root with check_session_root in session_root_contract
        let live = session_root(5, 9, 9, 5, 5, 'S');
        assert(live);
        let ok = session_root(pid, saved, start, session, group, state);
        assert(ok ==> saved == start && group == session && session == pid && state != 'X' && state != 'Z');
    }

    pub fn check_session_member(start: u64, root: Option<u64>) {
        let old = session_member(7,Some(8));
        assert(!old); // checks session_member_rule as session_member with check_session_member in session_member_contract
        let same = session_member(7,Some(7));
        assert(same);
        let member = session_member(start,root);
        assert(member ==> root.is_some() && root.unwrap() <= start);
    }

    pub fn check_writer_descendant(pid: i32, start: u64, parent: Option<u64>, session: Option<u64>) {
        let init = writer_descendant(1, 5, Some(4), None);
        assert(!init); // checks writer_descendant_rule as writer_descendant with check_writer_descendant in writer_descendant_contract
        let detached = writer_descendant(9, 5, Some(6), Some(5));
        assert(detached);
        let owned = writer_descendant(pid,start,parent,session);
        assert(owned ==> pid > 1 && (parent.is_some() || session.is_some()));
        assert(owned && session.is_none() ==> parent.unwrap() <= start);
    }

    pub fn check_setup_exempt(state: char, current: (i32, u64), ancestor: Option<i32>, sibling: Option<i32>, snapshot: Option<(i32, u64)>) {
        let reused = setup_exempt('S',(42,101),None,None,Some((42,100)));
        assert(!reused); // checks setup_exempt_rule as setup_exempt with check_setup_exempt in setup_exempt_contract
        let prior = setup_exempt('S',(42,100),None,None,Some((42,100)));
        assert(prior);
        let wrong_pid = setup_exempt('S',(42,100),Some(7),Some(9),Some((43,100)));
        assert(!wrong_pid);
        let skip = setup_exempt(state,current,ancestor,sibling,snapshot);
        assert(skip && state != 'Z' && state != 'X' && ancestor != Some(current.0) && sibling != Some(current.0) ==> snapshot == Some(current));
        assert(snapshot == Some(current) ==> skip);
        assert(!skip ==> ancestor != Some(current.0) && sibling != Some(current.0));
    }

    pub fn check_checkout_site(index: usize, observed: &[u8], expected: &[u8]) {
        let old: &[u8] = &[97u8;3];
        let other: &[u8] = &[98u8;3];
        assert(old@[0] != other@[0]);
        assert(!same_bytes(old@,other@)) by {
            if same_bytes(old@,other@) {
                assert forall|i:int| 0 <= i < other@.len() implies #[trigger] old@[i] == other@[i] by {
                    assert(old@[0+i] == other@[i]);
                }
            }
        }
        let foreign = checkout_site(1, old, other);
        assert(foreign.is_none()); // checks checkout_site_rule as checkout_site with check_checkout_site in checkout_site_contract
        let quarantined = checkout_site(2,old,other);
        assert(quarantined.is_none());
        let named = checkout_site(0, old, other);
        assert(named == Some(false));
        let matched = checkout_site(2, b"id", b"id");
        assert(matched == Some(true));
        let site = checkout_site(index, observed, expected);
        assert(site == Some(true) ==> observed@.len() == expected@.len());
        assert forall|i:int| site == Some(true) && 0 <= i < expected@.len() implies #[trigger] observed@[i] == expected@[i] by {
            assert(observed@[0+i] == expected@[i]);
        }
        assert(site == Some(false) ==> index == 0 && observed@ != expected@);
        assert(site.is_none() ==> index != 0 && observed@ != expected@);
    }

    pub fn check_isolation_source(historical: bool, source: Option<&[&[u8]]>, name: &[u8], workspace_id: &[u8]) {
        let live: &[u8] = &[97u8;5];
        let original: &[u8] = &[98u8;8];
        let swapped: &[&[u8]] = &[b".cma", b"preparing", live];
        let foreign = isolation_source(true,Some(swapped),live,original);
        assert(!foreign); // checks isolation_source_rule as isolation_source with check_isolation_source in isolation_source_contract
        let valid: &[&[u8]] = &[b".cma", b"removing", original];
        let recovered = isolation_source(true,Some(valid),live,original);
        assert(recovered);
        let absent = isolation_source(true,None,live,original);
        assert(!absent);
        let current = isolation_source(false,None,live,original);
        assert(current);
        let allowed = isolation_source(historical,source,name,workspace_id);
        assert(allowed && historical ==> source.is_some());
        if allowed && source.is_some() {
            let ghost parts = source.unwrap()@;
            assert(parts.len() == 1 || (historical && parts.len() == 3));
            assert(parts.len() == 1 ==> parts[0]@.len() == name@.len());
            if source.unwrap().len() == 3 {
                assert(parts[0]@.len() == 4 && parts[2]@.len() == workspace_id@.len());
                assert forall|i:int| 0 <= i < workspace_id@.len() implies #[trigger] parts[2]@[i] == workspace_id@[i] by {
                    assert(parts[2]@[0+i] == workspace_id@[i]);
                }
            }
        }
    }

    pub fn check_isolation_key(saved: (&[u8], &[u8], &[u8]), requested: (&[u8], &[u8], &[u8])) {
        let old: &[u8] = &[97u8;1];
        let other: &[u8] = &[98u8;1];
        assert(old@[0] != other@[0]);
        assert(!same_bytes(old@,other@)) by {
            if same_bytes(old@,other@) {
                assert forall|i:int| 0 <= i < other@.len() implies #[trigger] old@[i] == other@[i] by {
                    assert(old@[0+i] == other@[i]);
                }
            }
        }
        let swapped = isolation_key((b"op",old,b"name"),(b"op",other,b"name"));
        assert(!swapped); // checks isolation_key_rule as isolation_key with check_isolation_key in isolation_key_contract
        let ours = isolation_key((b"op",b"a",b"name"),(b"op",b"a",b"name"));
        assert(ours);
        let valid = isolation_key(saved,requested);
        assert(valid ==> saved.0@.len() == requested.0@.len() && saved.1@.len() == requested.1@.len() && saved.2@.len() == requested.2@.len());
        assert forall|i:int| valid && 0 <= i < requested.0@.len() implies #[trigger] saved.0@[i] == requested.0@[i] by {
            assert(saved.0@[0+i] == requested.0@[i]);
        }
        assert forall|i:int| valid && 0 <= i < requested.1@.len() implies #[trigger] saved.1@[i] == requested.1@[i] by {
            assert(saved.1@[0+i] == requested.1@[i]);
        }
        assert forall|i:int| valid && 0 <= i < requested.2@.len() implies #[trigger] saved.2@[i] == requested.2@[i] by {
            assert(saved.2@[0+i] == requested.2@[i]);
        }
    }

    pub fn check_marker_shape(regular: bool, size: u64) {
        let oversized = marker_shape(true,65);
        assert(!oversized); // checks marker_shape_rule as marker_shape with check_marker_shape in marker_shape_contract
        let edge = marker_shape(true,64);
        assert(edge);
        let read = marker_shape(regular,size);
        assert(read ==> regular && size < 65);
        assert(regular && size <= 64 ==> read);
    }

    pub fn check_trash_digest(expected: &[u8], actual: &[u8]) {
        let empty = trash_digest(b"",b"");
        assert(!empty); // checks trash_digest_rule as trash_digest with check_trash_digest in trash_digest_contract
        let id = b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let exact = trash_digest(id,id);
        assert(exact);
        let accepted = trash_digest(expected,actual);
        assert(accepted ==> expected@.len() == 64 && actual@.len() == 64);
        assert forall|i:int| accepted && 0 <= i < 64 implies #[trigger] expected@[i] == actual@[i] by {
            assert(expected@[0+i] == actual@[i]);
        }
    }
}
