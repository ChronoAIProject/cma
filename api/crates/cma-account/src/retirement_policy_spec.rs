verus! {

pub open spec fn retirement_parent_rule<L>(
    parent: Option<RetirementParent<L>>,
    expected_shard: i64,
    result: RetirementAdmission<L>,
) -> bool {
    match result {
        RetirementAdmission::Ready => parent.is_none(),
        RetirementAdmission::Blocked => parent.is_some()
            && (!parent->Some_0.custody_ready || parent->Some_0.shard != Some(expected_shard)),
        RetirementAdmission::CheckSeal(lease) => parent.is_some() && parent->Some_0.custody_ready
            && parent->Some_0.shard == Some(expected_shard) && lease == parent->Some_0.lease,
    }
}

pub open spec fn retirement_reference_rule<K>(
    reference: RetirementReference<K>,
    result: RetirementReferenceAction<K>,
) -> bool {
    let (settled, adopted, keys) = match reference {
        RetirementReference::Adopted { prepared_adoption, settled } => (settled, prepared_adoption, None),
        RetirementReference::Supplemental { keys, settled } => (settled, false, keys),
    };
    match result {
        RetirementReferenceAction::Cleared => (adopted && settled == Some(true))
            || (reference is Supplemental && (keys.is_none() || settled == Some(true))),
        RetirementReferenceAction::Blocked => (reference is Adopted && !adopted)
            || ((adopted || keys.is_some()) && settled == Some(false)),
        RetirementReferenceAction::ReadAdopted => adopted && settled.is_none(),
        RetirementReferenceAction::ReadSupplemental(requested) =>
            keys == Some(requested) && settled.is_none(),
    }
}

pub open spec fn retirement_credential_action_rule<K>(
    observation: RetirementCredentialObservation<K>,
    result: RetirementCredentialAction<K>,
) -> bool {
    match result {
        RetirementCredentialAction::Blocked => observation == RetirementCredentialObservation::LateKey(None)
            || observation == RetirementCredentialObservation::ScheduledSupplement(None),
        RetirementCredentialAction::ReadSealThenSchedule(key) =>
            observation == RetirementCredentialObservation::LateKey(Some(key)),
        RetirementCredentialAction::Deferred => match observation {
            RetirementCredentialObservation::ScheduledSupplement(Some(_)) => true,
            _ => false,
        },
    }
}

pub open spec fn retirement_seal_permission_rule<L>(allowed: bool, lease: L, result: Option<L>) -> bool {
    &&& (result.is_some() <==> allowed)
    &&& (result.is_some() ==> result->Some_0 == lease)
}

pub open spec fn sweep_exclusion_rule(result: (&str, &str, bool)) -> bool {
    &&& result.0@ == "account_erasure_claim_v1"@
    &&& result.1@ == "$exists"@
    &&& !result.2
}


pub open spec fn late_credential_discovery_rule(managed: bool, current: bool, pending: bool, revocations: usize, result: bool) -> bool {
    !result <==> !managed || current || pending || revocations > 0
}

pub open spec fn late_credential_issuance_rule(accepted: bool, evidence_owner: &str, sandbox_owner: &str, result: bool) -> bool {
    result <==> evidence_owner@ == sandbox_owner@ && accepted
}

}
