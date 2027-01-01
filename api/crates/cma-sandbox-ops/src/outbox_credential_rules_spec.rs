use crate::credential_material_rules::{matched_retirement_authority, owner_scopes_equal};

verus! {
pub open spec fn credential_gate_rule(parked: bool, admitted: bool, recovery: bool, result: ReauthorizationGate) -> bool {
    match result {
        ReauthorizationGate::Hold => parked && !recovery,
        ReauthorizationGate::Qualify => recovery && (parked || admitted),
        ReauthorizationGate::Original => !parked && (!admitted || !recovery),
    }
}
pub open spec fn credential_grant_baseline_rule<T>(sealed: Option<T>, result: GrantBaseline<T>) -> bool {
    match result {
        GrantBaseline::Original => sealed is None,
        GrantBaseline::Inspect(baseline) => sealed == Some(baseline),
    }
}

pub open spec fn credential_grant_rule(
    baseline: RetirementVersion, admitted: Option<RetirementVersion>, observed: RetirementVersion,
    result: GrantDisposition,
) -> bool {
    let same_scope = owner_scopes_equal(&observed.scope, &baseline.scope);
    match result {
        GrantDisposition::Hold => !same_scope,
        GrantDisposition::Send => same_scope && admitted is Some
            && matched_retirement_authority(admitted.unwrap(), observed, None),
        GrantDisposition::CheckInitial => same_scope && admitted is None,
        GrantDisposition::CheckReplacement => same_scope && admitted is Some
            && !matched_retirement_authority(admitted.unwrap(), observed, None),
    }
}
pub open spec fn credential_receipt_rule(provider: bool, owner: bool, key: bool, pending: bool, valid_id: bool, revision: u64, result: ReceiptDisposition) -> bool {
    let authority = provider && owner && key;
    match result {
        ReceiptDisposition::Verified => authority && !pending && valid_id && revision > 0,
        ReceiptDisposition::ProofUnavailable => authority && pending,
        ReceiptDisposition::AuthorityMismatch => !authority || (!pending && (!valid_id || revision == 0)),
    }
}
pub open spec fn credential_quiesce_at_rule(anchor: i64, window: i64, result: i64) -> bool {
    let sum = anchor as int + window as int;
    &&& (sum < i64::MIN ==> result == i64::MIN)
    &&& (i64::MIN <= sum <= i64::MAX ==> result == sum)
    &&& (i64::MAX < sum ==> result == i64::MAX)
}
pub open spec fn credential_mint_listing_rule(revoked: usize, quiescence: Option<(Option<i64>, i64)>, pre_read: Option<i64>, result: MintListingDecision) -> bool {
    match (quiescence, pre_read) {
        (Some((anchor, window)), Some(read)) if revoked == 0 => {
            let base = if anchor.is_some() { anchor.unwrap() } else { read };
            let sum = base as int + window as int;
            let limit = if sum < i64::MIN { i64::MIN as int } else if sum > i64::MAX { i64::MAX as int } else { sum };
            match result {
                MintListingDecision::Settle => false,
                MintListingDecision::Watch => read >= limit,
                MintListingDecision::Defer { due, anchor: updated } =>
                    read < limit && due == limit &&
                    updated == (if anchor.is_none() { Some(read) } else { None }),
            }
        },
        _ => result is Settle,
    }
}

pub open spec fn credential_merge_deferral_rule(prior: Option<(i64, Option<i64>)>, due: i64, anchor: Option<i64>, result: (i64, Option<i64>)) -> bool {
    match prior {
        None => result == (due, anchor),
        Some((old_due, old_anchor)) =>
            result.0 >= old_due && result.0 >= due && (result.0 == old_due || result.0 == due)
            && result.1 == (if old_anchor.is_some() { old_anchor } else { anchor }),
    }
}
pub open spec fn credential_http_refusal_rule(status: Option<u16>, result: HttpRefusal) -> bool {
    let transient = status.is_none() || status == Some(408u16) || status == Some(429u16)
        || (status.is_some() && 500 <= status.unwrap() <= 599);
    match result {
        HttpRefusal::Unavailable => transient,
        HttpRefusal::Reauthorization => status == Some(401u16),
        HttpRefusal::AuthorityMismatch => !transient && status != Some(401u16),
    }
}
pub open spec fn credential_delete_replay_rule(status: u16, key_only: bool, result: bool) -> bool {
    result <==> (status == 404 || (key_only && status == 409))
}
pub open spec fn credential_watch_backoff_rule(attempts: u64, result: i64) -> bool {
    match result {
        15_000 => attempts == 0,
        30_000 => attempts == 1,
        60_000 => attempts == 2,
        120_000 => attempts == 3,
        300_000 => attempts == 4,
        600_000 => attempts >= 5,
        _ => false,
    }
}
}
