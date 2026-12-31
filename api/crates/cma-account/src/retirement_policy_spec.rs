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

pub open spec fn supplemental_debt_envelope_rule(e: SupplementalDebtEnvelope<'_>, result: bool) -> bool {
    let identity_bound = e.identity_fields == 3 && e.generation >= 1
        && e.captured_generation == Some(e.generation);
    let parent_bound = e.shard == e.expected_shard && e.fence >= 1
        && e.resource_kind.is_some() && e.resource_kind->Some_0@ == "sandbox"@
        && e.resource_id.is_some() && e.resource_id->Some_0@ == e.sandbox@;
    let effect_bound = e.kind.is_some() && e.kind->Some_0@ == e.credential_kind@
        && e.null_source_guard && e.exact_target;
    result <==> identity_bound && parent_bound && effect_bound
}

pub open spec fn supplemental_debt_keys_rule(id: Option<&str>, debt_key: Option<&str>, expected: &str, result: bool) -> bool {
    !result <==> id.is_none() || debt_key.is_none() || id->Some_0@ != expected@ || debt_key->Some_0@ != expected@
}

pub open spec fn supplement_settlement_rule<K>(valid_receipt: bool, key: K, result: SupplementSettlement<K>) -> bool {
    match result {
        SupplementSettlement::Consume(observed) => valid_receipt && observed == key,
        SupplementSettlement::Reject => !valid_receipt,
    }
}

pub open spec fn retirement_provider_key_rule(
    material_managed: bool, valid_provider_id: bool, provided_key: bool, result: bool,
) -> bool {
    !result <==> !material_managed || !valid_provider_id || provided_key
}

pub open spec fn retirement_credential_route_rule(
    connection: Option<String>, route: Option<(String, bool)>, result: Result<Option<String>, RetirementRouteRefused>,
) -> bool {
    let eligible = route.is_some() && route->Some_0.1
        && (connection.is_none() || connection->Some_0@ == route->Some_0.0@);
    &&& (result.is_err() <==> route.is_some() && !eligible)
    &&& (route.is_none() ==> result == Ok(connection))
    &&& (eligible ==> result.is_ok() && result->Ok_0.is_some()
         && result->Ok_0->Some_0@ == route->Some_0.0@)
}

pub open spec fn retirement_foreign_revocation_rule<K>(late_key: K, foreign_revocation: bool, result: Option<K>) -> bool {
    &&& (result.is_none() <==> foreign_revocation)
    &&& (result.is_some() ==> result == Some(late_key))
}

}
