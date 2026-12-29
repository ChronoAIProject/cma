verus! {

pub open spec fn candidate_expiry(candidate: &LaneCandidateRelease, now: i64, expired: bool) -> bool {
    expired == (candidate.deadline_at_ms <= now)
}

pub open spec fn release_successor(lane: &LaneRelease, result: Result<u64, WarmPoolModelError>) -> bool {
    let high = match lane.candidate {
        Some(candidate) if candidate.release_seq > lane.release_seq => candidate.release_seq,
        _ => lane.release_seq,
    };
    if high < 9223372036854775807 { result == Ok((high + 1) as u64) }
    else { result == Err(WarmPoolModelError::SignedRangeOverflow("release_seq")) }
}

pub open spec fn promotion_error(lane: &LaneRelease, id: &str, seq: u64, now: i64) -> Option<CandidatePromotionError> {
    if seq <= lane.release_seq { Some(CandidatePromotionError::StaleReleaseSeq) }
    else { match lane.candidate {
        None => Some(CandidatePromotionError::NoActiveCandidate),
        Some(candidate) => {
            if seq != candidate.release_seq { Some(CandidatePromotionError::StaleReleaseSeq) }
            else if id@ != candidate.pool_id@ { Some(CandidatePromotionError::CandidatePoolMismatch) }
            else if now >= candidate.deadline_at_ms { Some(CandidatePromotionError::CandidateExpired) }
            else { None }
        },
    } }
}

pub open spec fn promotion_validation(lane: &LaneRelease, id: &str, seq: u64, now: i64,
    result: Result<&LaneCandidateRelease, CandidatePromotionError>) -> bool {
    match (promotion_error(lane,id,seq,now), result) {
        (Some(e), Err(r)) => e == r,
        (None, Ok(candidate)) => lane.candidate == Some(*candidate),
        _ => false,
    }
}

pub open spec fn promotion_result(lane: &LaneRelease, id: &str, seq: u64, now: i64,
    result: Result<(LaneRelease, Option<String>), CandidatePromotionError>) -> bool {
    match (promotion_error(lane,id,seq,now), result) {
        (Some(e), Err(r)) => e == r,
        (None, Ok((next, previous))) => {
            let candidate = lane.candidate->Some_0;
            &&& next.lane == lane.lane && next.status == lane.status && next.shard_id == lane.shard_id
            &&& next.release_seq == seq && next.release_seq > lane.release_seq
            &&& next.active_image.is_some() && (next.active_image->Some_0)@ == candidate.target_image@
            &&& next.active_default_pool_id.is_some() && (next.active_default_pool_id->Some_0)@ == id@
            &&& next.candidate.is_none()
            &&& next.active_operator_replicas == lane.active_operator_replicas && match (next.op_lease, lane.op_lease) {
                (Some(a), Some(b)) => super::lease::same_lease(&a, &b),
                (None, None) => true,
                _ => false,
            }
            &&& match (previous, lane.active_default_pool_id) {
                (Some(new), Some(old)) => new@ == old@,
                (None, None) => true,
                _ => false,
            }
        },
        _ => false,
    }
}

pub open spec fn pool_reference(lane: &LaneRelease, id: &str, result: bool) -> bool {
    result == ((lane.active_default_pool_id.is_some() && (lane.active_default_pool_id->Some_0)@ == id@)
        || (lane.candidate.is_some() && lane.candidate->Some_0.pool_id@ == id@))
}

}

verus! {
pub open spec fn lane_release_label(status: LaneReleaseStatus, text: &str) -> bool {
    text@ == "active"@
}

pub open spec fn candidate_error(candidate: &LaneCandidateRelease) -> Option<WarmPoolModelError> {
    if candidate.pool_id@.len() == 0 { Some(WarmPoolModelError::EmptyField("candidate.pool_id")) }
    else if candidate.target_image@.len() == 0 { Some(WarmPoolModelError::EmptyField("candidate.target_image")) }
    else if candidate.release_seq == 0 { Some(WarmPoolModelError::NonMonotonicCandidateSeq {lane_seq:0,candidate_seq:0}) }
    else if candidate.release_seq > 9223372036854775807 { Some(WarmPoolModelError::SignedRangeOverflow("candidate.release_seq")) }
    else if candidate.deadline_at_ms < candidate.registered_at_ms {
        Some(WarmPoolModelError::InvalidCandidateWindow {registered_at_ms:candidate.registered_at_ms,deadline_at_ms:candidate.deadline_at_ms})
    } else { None }
}

pub open spec fn candidate_validation(candidate: &LaneCandidateRelease, r: Result<(), WarmPoolModelError>) -> bool {
    r == match candidate_error(candidate) { Some(e) => Err(e), None => Ok(()) }
}

pub open spec fn candidate_at(id: String, image: String, seq: u64, at: i64) -> LaneCandidateRelease {
    LaneCandidateRelease {
        pool_id: id, target_image: image, release_seq: seq, registered_at_ms: at, deadline_at_ms: (at + 900000) as i64,
    }
}

pub open spec fn candidate_construction(id: String, image: String, seq: u64, at: i64,
    result: Result<LaneCandidateRelease, WarmPoolModelError>) -> bool {
    let intended = candidate_at(id,image,seq,at);
    result == if at + 900000 > i64::MAX { Err(WarmPoolModelError::SignedRangeOverflow("deadline_at_ms")) }
    else { match candidate_error(&intended) { Some(error) => Err(error), None => Ok(intended) } }
}

pub open spec fn lane_bootstrap(kind: WarmPoolLane, lane: LaneRelease) -> bool {
    &&& lane.lane == kind && lane.status is Active
    &&& super::model::lane_shard(kind,lane.shard_id) && lane.release_seq == 0
    &&& lane.active_image.is_none() && lane.active_default_pool_id.is_none()
    &&& lane.active_operator_replicas.is_none() && lane.candidate.is_none() && lane.op_lease.is_none()
}

pub open spec fn lane_error(lane: &LaneRelease) -> Option<WarmPoolModelError> {
    let expected = if lane.lane is Machine { 900u16 } else { 157u16 };
    if lane.shard_id != expected {
        Some(WarmPoolModelError::ShardMismatch {expected,actual:lane.shard_id})
    } else if lane.release_seq > 9223372036854775807 { Some(WarmPoolModelError::SignedRangeOverflow("release_seq")) }
    else if lane.active_image.is_some() && (lane.active_image->Some_0)@.len() == 0 {
        Some(WarmPoolModelError::EmptyField("active_image"))
    } else if lane.active_default_pool_id.is_some() && (lane.active_default_pool_id->Some_0)@.len() == 0 {
        Some(WarmPoolModelError::EmptyField("active_default_pool_id"))
    } else if lane.active_operator_replicas.is_some() && lane.active_operator_replicas->Some_0 > 1000 {
        Some(WarmPoolModelError::ReplicasOutOfRange {value:lane.active_operator_replicas->Some_0})
    } else {
        match lane.candidate {
            None => None,
            Some(candidate) => {
                let error = candidate_error(&candidate);
                if error.is_some() { error }
                else if candidate.release_seq <= lane.release_seq {
                    Some(WarmPoolModelError::NonMonotonicCandidateSeq {lane_seq:lane.release_seq,candidate_seq:candidate.release_seq})
                } else { None }
            },
        }
    }
}

pub open spec fn lane_validation(lane: &LaneRelease, r: Result<(), WarmPoolModelError>) -> bool {
    r == match lane_error(lane) { Some(e) => Err(e), None => Ok(()) }
}

pub open spec fn optional_text(a: Option<String>, b: Option<String>) -> bool {
    match (a,b) { (None,None) => true, (Some(x),Some(y)) => x@ == y@, _ => false }
}

pub open spec fn existing_lane_preserved(old: &LaneRelease, next: &LaneRelease) -> bool {
    &&& next.lane == old.lane && next.status == old.status && next.shard_id == old.shard_id
    &&& next.release_seq == old.release_seq && next.active_operator_replicas == old.active_operator_replicas
    &&& optional_text(next.active_image,old.active_image)
    &&& optional_text(next.active_default_pool_id,old.active_default_pool_id)
    &&& match (next.op_lease,old.op_lease) {
        (None,None) => true, (Some(a),Some(b)) => super::lease::same_lease(&a,&b), _ => false
    }
}

pub open spec fn stage_release(old: &LaneRelease, id: String, image: String, at: i64,
    result: Result<(LaneRelease,Option<String>), WarmPoolModelError>) -> bool {
    let seq = if old.candidate.is_some() && (old.candidate->Some_0).release_seq > old.release_seq {
        (old.candidate->Some_0).release_seq
    } else { old.release_seq };
    let candidate = candidate_at(id,image,(seq+1) as u64,at);
    let refusal = if lane_error(old).is_some() { lane_error(old) }
    else if seq >= 9223372036854775807 { Some(WarmPoolModelError::SignedRangeOverflow("release_seq")) }
    else if at + 900000 > i64::MAX { Some(WarmPoolModelError::SignedRangeOverflow("deadline_at_ms")) }
    else { candidate_error(&candidate) };
    match (refusal,result) {
        (Some(e),Err(actual)) => e == actual,
        (None,Ok((next,previous))) => {
            &&& lane_error(&next).is_none()
            &&& existing_lane_preserved(old,&next)
            &&& next.candidate == Some(candidate)
            &&& match old.candidate {
                Some(prior) => previous.is_some() && (previous->Some_0)@ == prior.pool_id@,
                None => previous.is_none(),
            }
        },
        _ => false,
    }
}
}
