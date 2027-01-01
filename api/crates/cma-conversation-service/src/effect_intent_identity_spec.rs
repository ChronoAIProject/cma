verus! {

pub open spec fn effect_execution_identity(record: EffectExecution<'_>) -> (
    Seq<char>, Seq<char>, u64, Seq<char>, Seq<char>, Seq<char>, u64,
    (u8, Seq<char>, Seq<char>, Seq<char>),
) {
    (record.command@, record.fingerprint@, record.dispatch, record.prompt@,
        record.turn@, record.agent@, record.attempt,
        (record.receiver.kind, record.receiver.instance@, record.receiver.incarnation@, record.receiver.boot@))
}

pub open spec fn effect_authority_identity(record: EffectAuthority<'_>) -> (Seq<char>, Seq<char>, Seq<char>, u8) {
    (record.owner@, record.actor@, record.target@, record.capability)
}

pub open spec fn effect_share_identity(record: EffectShare<'_>) -> (Seq<char>, Seq<char>, u64, u64, Seq<char>, u8, u64, Seq<char>) {
    (record.origin@, record.share@, record.generation, record.share_revision, record.target@,
        record.capability, record.policy_revision, record.actor@)
}

pub open spec fn same_effect_grant(left: EffectGrant<'_>, right: EffectGrant<'_>) -> bool {
    match (left, right) {
        (EffectGrant::Share(left), EffectGrant::Share(right)) => effect_share_identity(left) == effect_share_identity(right),
        (EffectGrant::Owner(left), EffectGrant::Owner(right))
        | (EffectGrant::Operator(left), EffectGrant::Operator(right)) => effect_authority_identity(left) == effect_authority_identity(right),
        (EffectGrant::Organization { authority: left, issuer, organization, role },
         EffectGrant::Organization { authority: right, issuer: next_issuer, organization: next_organization, role: next_role }) =>
            (effect_authority_identity(left), issuer@, organization@, role@)
                == (effect_authority_identity(right), next_issuer@, next_organization@, next_role@),
        (EffectGrant::Binding { authority: left, binding, generation },
         EffectGrant::Binding { authority: right, binding: next_binding, generation: next_generation }) =>
            (effect_authority_identity(left), binding@, generation)
                == (effect_authority_identity(right), next_binding@, next_generation),
        _ => false,
    }
}

pub open spec fn same_effect_intent_rule(expected: EffectIntent<'_>, observed: EffectIntent<'_>, result: bool) -> bool {
    let expected_provider = match expected.provider_idempotency { Some(id) => Some(id@), None => None };
    let observed_provider = match observed.provider_idempotency { Some(id) => Some(id@), None => None };
    let same_request = (expected.id@, expected.registration@, expected.operation, expected.request@, expected_provider)
        == (observed.id@, observed.registration@, observed.operation, observed.request@, observed_provider);
    result <==> same_request && effect_execution_identity(expected.execution) == effect_execution_identity(observed.execution)
        && same_effect_grant(expected.grant, observed.grant)
}

}
