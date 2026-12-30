verus! {

pub open spec fn revision_rule(previous: Option<u64>, result: Result<u64, EvidenceError>) -> bool {
    let revision = previous.unwrap_or(0) as int + 1;
    match result {
        Ok(next) => next as int == revision && next <= i64::MAX,
        Err(reason) => reason == EvidenceError::Corrupt && revision > i64::MAX,
    }
}

pub open spec fn publication_hold_rule(
    prior: Option<&str>, attribution_conflict: bool, resource_changed: bool, result: Option<&str>,
) -> bool {
    &&& (resource_changed ==> (result matches Some(reason) && reason@ == "immutable_resource_conflict"@))
    &&& (!resource_changed && prior.is_some() ==> result == prior)
    &&& (!resource_changed && prior.is_none() && attribution_conflict ==>
        (result matches Some(reason) && reason@ == "physical_attribution_conflict"@))
    &&& (result.is_none() <==> !resource_changed && prior.is_none() && !attribution_conflict)
}

pub open spec fn manifest_size_rule(bytes: usize, result: bool) -> bool {
    result <==> bytes <= 4_194_304
}

pub open spec fn refresh_decision_rule(
    predecessor: bool, previous_evidence: bool, complete: bool, frozen: bool,
    result: Result<RefreshDecision, EvidenceError>,
) -> bool {
    match result {
        Ok(RefreshDecision::First) => !predecessor,
        Ok(RefreshDecision::MissingSource) => predecessor && previous_evidence && !complete,
        Ok(RefreshDecision::CompareEvidence) => predecessor && previous_evidence && complete && frozen,
        Err(reason) => reason == EvidenceError::Corrupt && predecessor
            && (!previous_evidence || (complete && !frozen)),
    }
}

pub open spec fn retained_manifest_rule(
    version: u8, unheld: bool, minute: u64, retained_minute: u64, fact_minute: u64,
    identity: [bool; 8], result: bool,
) -> bool {
    result <==> version == 1 && unheld && minute == retained_minute && minute == fact_minute
        && forall |index: int| 0 <= index < 8 ==> #[trigger] identity@[index]
}

pub open spec fn metric_refresh_rule(
    old_coverage: u128, new_coverage: u128, had_quantity: bool, still_proved: bool,
    result: bool,
) -> bool {
    !result <==> new_coverage < old_coverage || (had_quantity && !still_proved)
}

pub open spec fn binding_revocation_rule(
    assignment_matches: bool, previous: u64, new: u64, unattributed: bool, result: bool,
) -> bool {
    result <==> assignment_matches && previous < new && unattributed
}

pub open spec fn bridge_bounds_rule(original: Range, proof: Range, result: Range) -> bool {
    &&& result.from >= original.from && result.from >= proof.from
    &&& (result.from == original.from || result.from == proof.from)
    &&& result.to >= result.from
    &&& (result.to > result.from ==> result.to <= original.to && result.to <= proof.to
        && (result.to == original.to || result.to == proof.to))
    &&& (result.to == result.from <==> original.to <= result.from || proof.to <= result.from)
}

pub open spec fn extend_support_rule(covered_to: u64, interval: Range, result: Option<u64>) -> bool {
    match result {
        None => covered_to < interval.from,
        Some(end) => interval.from <= covered_to && end >= covered_to && end >= interval.to
            && (end == covered_to || end == interval.to),
    }
}

pub open spec fn observation_range_rule(minute: u64, result: Range) -> bool {
    &&& result.to as int == minute as int + 180
    &&& result.from as int == if minute < 120 { 0 } else { minute as int - 120 }
}

pub open spec fn binding_bridge_rule(
    sandbox_matches: bool, owner_matches: bool, bridge_found: bool, result: BindingBridgeAction,
) -> bool {
    match result {
        BindingBridgeAction::KeepForeign => !sandbox_matches || !owner_matches,
        BindingBridgeAction::WithdrawAttribution => sandbox_matches && owner_matches && !bridge_found,
        BindingBridgeAction::UseSegments => sandbox_matches && owner_matches && bridge_found,
    }
}

pub open spec fn assignment_matches_rule(fields: [bool; 14], result: bool) -> bool {
    result <==> forall |index: int| 0 <= index < 14 ==> #[trigger] fields@[index]
}

}
