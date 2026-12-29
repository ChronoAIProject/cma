use cma_runtime::decisions::*;
use vstd::prelude::*;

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
}
