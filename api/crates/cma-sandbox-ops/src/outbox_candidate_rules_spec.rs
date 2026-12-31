use crate::outbox_rules::outbox_attempt_error_tag_rule;

verus! {

pub open spec fn candidate_origin_rule<O, E>(
    claim: ClaimMetadata, identity: Result<Option<O>, E>, result: Result<Option<O>, AttemptError>,
) -> bool {
    match result {
        Ok(origin) => claim.valid && identity == Ok(origin),
        Err(error) => error is InvalidEnvelope && (!claim.valid || identity is Err),
    }
}

pub open spec fn candidate_payload_rule<P, E>(decoded: Result<P, E>, result: Result<P, AttemptError>) -> bool {
    match result {
        Ok(value) => decoded == Ok(value),
        Err(error) => error is InvalidPayload && decoded is Err,
    }
}

pub open spec fn candidate_parked_rule(
    kind: CompensationDebtKind, observed: CandidateLastError<'_>, parked: Option<bool>,
) -> bool {
    let strict = kind is CredentialRevoke;
    match observed {
        CandidateLastError::Missing => parked == Some(false),
        CandidateLastError::Other => parked == if strict { None } else { Some(false) },
        CandidateLastError::String(value) => {
            let reauthorization = outbox_attempt_error_tag_rule(AttemptError::ReauthorizationRequired, value);
            let known = recognized_candidate_error(value);
            match parked {
                Some(flag) => flag == reauthorization && (!strict || known),
                None => strict && !known,
            }
        }
    }
}

pub open spec fn recognized_candidate_error(tag: &str) -> bool {
    ||| outbox_attempt_error_tag_rule(AttemptError::ReauthorizationRequired, tag)
    ||| outbox_attempt_error_tag_rule(AttemptError::Unavailable, tag)
    ||| outbox_attempt_error_tag_rule(AttemptError::AuthorityMismatch, tag)
    ||| outbox_attempt_error_tag_rule(AttemptError::ProofUnavailable, tag)
    ||| outbox_attempt_error_tag_rule(AttemptError::InvalidPayload, tag)
    ||| outbox_attempt_error_tag_rule(AttemptError::InvalidEnvelope, tag)
    ||| outbox_attempt_error_tag_rule(AttemptError::CounterExhausted, tag)
}

pub open spec fn candidate_authority_rule<A, C, EA, EC>(
    admission: Result<Option<A>, EA>, authority: Result<Option<C>, EC>, parked: Option<bool>,
    result: Result<(Option<A>, Option<C>, bool), AttemptError>,
) -> bool {
    match result {
        Ok((a, c, p)) => admission == Ok(a) && authority == Ok(c) && parked == Some(p),
        Err(error) => error is InvalidEnvelope && (admission is Err || authority is Err || parked is None),
    }
}

pub open spec fn candidate_shard_rule(stored: i64, shard: Option<u16>) -> bool {
    match shard {
        Some(shard) => shard as int == stored as int,
        None => stored < 0 || stored > u16::MAX,
    }
}

pub open spec fn candidate_effect_prefix<'a, T>(
    observed: Seq<(&'static str, Option<&'a T>)>, end: int,
) -> Seq<(&'static str, &'a T)>
    decreases end
{
    if end <= 0 {
        Seq::empty()
    } else {
        let earlier = candidate_effect_prefix(observed, end - 1);
        match observed[end - 1] {
            (field, Some(value)) => earlier.push((field, value)),
            (_, None) => earlier,
        }
    }
}

pub open spec fn candidate_effect_fields_rule<'a, T>(
    observed: &[(&'static str, Option<&'a T>)], selected: Vec<(&'static str, &'a T)>,
) -> bool {
    selected@ == candidate_effect_prefix(observed@, observed@.len() as int)
}

pub open spec fn candidate_sealed_grant_rule(grants: &[Option<RetirementVersion>], result: Option<RetirementVersion>) -> bool {
    match result {
        Some(first) => grants@.len() > 0 && grants@[0] == Some(first)
            && forall|i: int| 0 <= i < grants@.len() ==> candidate_grant_agrees(#[trigger] grants@[i], first),
        None => grants@.len() == 0 || grants@[0] is None
            || exists|i: int| 0 <= i < grants@.len() && !candidate_grant_agrees(#[trigger] grants@[i], grants@[0].unwrap()),
    }
}

pub open spec fn candidate_grant_agrees(version: Option<RetirementVersion>, first: RetirementVersion) -> bool {
    match version {
        Some(version) => crate::credential_material_rules::matched_retirement_authority(first, version, None),
        None => false,
    }
}

}
