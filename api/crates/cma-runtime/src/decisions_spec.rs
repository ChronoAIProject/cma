use vstd::prelude::*;

verus! {
    pub open spec fn owner_is_admissible(
        current: Option<u64>, incoming: u64, exact_owner: bool, retired: bool, result: bool,
    ) -> bool {
        result <==> (forall|epoch: u64| current == Some(epoch) ==>
            incoming >= epoch && (incoming == epoch ==> exact_owner && !retired))
    }

    pub open spec fn owner_revocation(
        current: Option<u64>, incoming: u64, exact_owner: bool, result: Revocation,
    ) -> bool {
        let obsolete = exists|epoch: u64| current == Some(epoch) && epoch > incoming;
        let conflict = current == Some(incoming) && !exact_owner;
        &&& (result == Revocation::IgnoreObsolete <==> obsolete)
        &&& (result == Revocation::RefuseConflictingOwner <==> conflict)
        &&& (result == Revocation::Record <==> !obsolete && !conflict)
    }

    pub open spec fn session_supersession(
        announcement: Option<u64>, session: Option<u64>, exact_owner: bool,
        revoked: bool, result: bool,
    ) -> bool {
        result <==> (exists|target: u64| announcement == Some(target) &&
            (forall|epoch: u64| session == Some(epoch) ==>
                target >= epoch && (target == epoch ==> revoked || !exact_owner)))
    }

    pub open spec fn announcement_advances(
        current: Option<u64>, incoming: u64, exact_owner: bool, previous_revoked: bool,
        revoked: bool, result: bool,
    ) -> bool {
        result <==> (forall|epoch: u64| current == Some(epoch) ==> {
            &&& epoch <= incoming
            &&& (epoch == incoming ==> exact_owner && revoked && !previous_revoked)
        })
    }

    pub open spec fn origin_is_valid(origin: u64, offered: u64, result: bool) -> bool {
        result <==> 1 <= origin <= offered
    }

    pub open spec fn fence_refusal(accepted: u64, current: u64, result: Option<u64>) -> bool {
        &&& (result.is_none() <==> accepted >= current)
        &&& (result.is_some() ==> result == Some(current))
    }

    pub open spec fn begin_disposition(state: i64, has_outcome: bool, result: LedgerBegin) -> bool {
        &&& (result == LedgerBegin::Start <==> !has_outcome && state == 0)
        &&& (result == LedgerBegin::Resume <==> !has_outcome && state == 1)
        &&& (result == LedgerBegin::Replay <==> has_outcome && 2 <= state <= 4)
        &&& (result == LedgerBegin::Invalid <==> if has_outcome { state < 2 || state > 4 } else { state < 0 || state > 1 })
    }

    pub open spec fn failure_window(age: u64, expired: bool) -> bool {
        !expired <==> age < 10 * 60
    }

    pub open spec fn healthy_period(age: u64, healthy: bool) -> bool {
        !healthy <==> age < 60
    }

    pub open spec fn retry_schedule(
        failures: usize, prior: u64, healthy: bool, result: Option<RetryDelay>,
    ) -> bool {
        &&& (result.is_none() <==> failures >= 5)
        &&& (result.is_some() ==> {
            let delay = result.unwrap();
            &&& (healthy ==> delay.wait_seconds == 1)
            &&& (!healthy ==> delay.wait_seconds == prior)
            &&& delay.next_seconds <= 16
            &&& delay.next_seconds as int <= 2 * delay.wait_seconds as int
            &&& (delay.next_seconds == 16 || delay.next_seconds as int == 2 * delay.wait_seconds as int)
        })
    }

    pub open spec fn component_alphabet(byte: u8) -> bool {
        65 <= byte <= 90 || 97 <= byte <= 122 || 48 <= byte <= 57
            || byte == 45 || byte == 46 || byte == 95
    }

    pub open spec fn safe_component_name(bytes: &[u8], result: bool) -> bool {
        result <==> (1 <= bytes@.len() <= 64 && bytes@[0] != 46
            && forall|i: int| 0 <= i < bytes@.len() ==> component_alphabet(#[trigger] bytes@[i]))
    }

    pub open spec fn archive_slot_alphabet(byte: u8) -> bool {
        component_alphabet(byte) && byte != 46
    }

    pub open spec fn retained_alias_slot(bytes: &[u8], result: bool) -> bool {
        result <==> (bytes@.len() > 0
            && forall|i: int| 0 <= i < bytes@.len() ==> archive_slot_alphabet(#[trigger] bytes@[i]))
    }

    pub open spec fn relative_byte_envelope(bytes: &[u8], result: bool) -> bool {
        result <==> (1 <= bytes@.len() <= 1024
            && forall|i: int| 0 <= i < bytes@.len() ==> !(#[trigger] bytes@[i] == 0 || bytes@[i] == 92))
    }

    pub open spec fn credential_request_order(
        len: usize, requested: bool, available: bool, result: Result<(), CredentialRefusal>,
    ) -> bool {
        let identified = 1 <= len <= 256;
        let routed = requested ==> available;
        &&& (result == Err(CredentialRefusal::InvalidOperation) <==> !identified)
        &&& (result == Err(CredentialRefusal::GithubRouteUnavailable) <==> identified && !routed)
        &&& (result == Ok(()) <==> identified && routed)
    }

    pub open spec fn credential_phase(
        phase: Phase, result: Result<[Option<CredentialStep>; 4], CredentialRefusal>,
    ) -> bool {
        match result {
            Err(code) => phase == Phase::Provisioned && code == CredentialRefusal::InstallationPending,
            Ok(steps) =>
                (phase == Phase::Installed && steps@ == seq![
                    Some(CredentialStep::BindProxies),
                    Some(CredentialStep::Deliver),
                    Some(CredentialStep::StartProxies),
                    Some(CredentialStep::MarkCredentialed),
                ]) || (phase == Phase::Credentialed && steps@ == seq![Some(CredentialStep::Deliver), None, None, None]),
        }
    }

    pub open spec fn recovered_phase(has_result: bool, ready: bool, result: Option<Phase>) -> bool {
        &&& (result == Some(Phase::Provisioned) <==> !has_result)
        &&& (result == Some(Phase::Installed) <==> has_result && ready)
        &&& (result.is_none() <==> has_result && !ready)
    }

    pub open spec fn reconciled_phase(durable: Phase, current: Phase, result: Option<Phase>) -> bool {
        &&& (result == Some(Phase::Provisioned) <==> durable == Phase::Provisioned && current == Phase::Provisioned)
        &&& (result == Some(Phase::Installed) <==> durable == Phase::Installed && current != Phase::Credentialed)
        &&& (result == Some(Phase::Credentialed) <==> durable == Phase::Installed && current == Phase::Credentialed)
        &&& (result.is_none() <==> durable == Phase::Credentialed
            || (durable == Phase::Provisioned && current != Phase::Provisioned))
    }
}
