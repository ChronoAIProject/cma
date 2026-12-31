use crate::outbox_finality_rules::watch_target_evidence_rule;

verus! {

pub open spec fn target_tag(status: LateMintTargetStatus) -> WatchTarget {
    match status {
        LateMintTargetStatus::Active => WatchTarget::Active,
        LateMintTargetStatus::Revoked => WatchTarget::Revoked,
        LateMintTargetStatus::Exhausted => WatchTarget::Exhausted,
    }
}

pub open spec fn closed_target(target: LateMintWatchTargetState) -> bool {
    watch_target_evidence_rule(
        target_tag(target.status), target.observed_key_ids@.len() as usize,
        target.revoked_key_ids@.len() as usize, WatchTargetEvidence::Closed,
    )
}

pub open spec fn late_mint_target_evidence_rule(target: &LateMintWatchTargetState, result: WatchTargetEvidence) -> bool {
    watch_target_evidence_rule(
        target_tag(target.status), target.observed_key_ids@.len() as usize,
        target.revoked_key_ids@.len() as usize, result,
    )
}

pub open spec fn late_mint_target_closed_rule(target: &LateMintWatchTargetState, closed: bool) -> bool {
    closed <==> closed_target(*target)
}

}
