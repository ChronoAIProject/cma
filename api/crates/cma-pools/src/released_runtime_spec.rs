use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn lane_version(lane: ReleasedLane, agent: &str, machine: Option<&str>, result: Option<&str>) -> bool {
    let version = if lane is Agent { Some(agent) } else { machine };
    result == if version.is_some() && (version->Some_0)@.len() > 0 { version } else { None }
}

pub open spec fn pinned_image_rule(image: &str, valid: bool) -> bool {
    let bytes = image.spec_bytes();
    let at = bytes.len() - 72;
    valid == (at > 0 && bytes[at] == 64
        && crate::runtime_pointer::digest_bytes_rule(bytes.subrange(at + 1, bytes.len() as int), true))
}

pub open spec fn valid_release(record: &ReleasedLaneRecord) -> bool {
    &&& record.revision > 0 && record.active.revision > 0
    &&& pinned_text(record.active.image@)
    &&& match record.candidate {
        None => true,
        Some(candidate) => pinned_text(candidate.image@)
            && candidate.image@ != record.active.image@ && candidate.observation_id@.len() > 0,
    }
}

pub open spec fn pinned_text(text: Seq<char>) -> bool {
    let bytes = vstd::utf8::encode_utf8(text);
    let at = bytes.len() - 72;
    at > 0 && bytes[at] == 64
        && crate::runtime_pointer::digest_bytes_rule(bytes.subrange(at + 1, bytes.len() as int), true)
}

pub open spec fn validate_release(record: &ReleasedLaneRecord, result: Result<(), Refusal>) -> bool {
    result == if valid_release(record) { Ok(()) } else { Err(Refusal::Invalid) }
}

pub open spec fn active_view(a: ActiveRelease) -> (Seq<char>, u64, Seq<char>) {
    (a.image@, a.revision, a.promoted_at@)
}
pub open spec fn state_view(s: CandidateState) -> (u8, Seq<char>) {
    match s {
        CandidateState::Preparing => (0, Seq::empty()),
        CandidateState::Ready => (1, Seq::empty()),
        CandidateState::Refused { reason } => (2, reason@),
    }
}
pub open spec fn candidate_view(c: CandidateRelease) -> (Seq<char>, Seq<char>, (u8, Seq<char>), Seq<char>) {
    (c.image@, c.observation_id@, state_view(c.state), c.since@)
}
pub open spec fn candidates_match(a: Option<CandidateRelease>, b: Option<CandidateRelease>) -> bool {
    match (a,b) {
        (None,None) => true,
        (Some(x),Some(y)) => candidate_view(x) == candidate_view(y),
        _ => false,
    }
}
pub open spec fn same_record(a: &ReleasedLaneRecord, b: &ReleasedLaneRecord) -> bool {
    &&& a.lane == b.lane && a.revision == b.revision
    &&& active_view(a.active) == active_view(b.active)
    &&& candidates_match(a.candidate,b.candidate)
    &&& a.frozen == b.frozen && a.admissions == b.admissions
}
pub open spec fn same_authority(input: &ReleasedLaneRecord, output: &ReleasedLaneRecord) -> bool {
    &&& input.lane == output.lane
    &&& active_view(input.active) == active_view(output.active)
    &&& input.frozen == output.frozen
    &&& input.admissions == output.admissions
}

pub open spec fn release_admission(input: &ReleasedLaneRecord, image: &str, revision: u64,
    result: Result<ReleasedLaneRecord, Refusal>) -> bool {
    if input.active.image@ != image@ || input.active.revision != revision {
        result == Err(Refusal::Stale)
    } else if input.admissions == u64::MAX {
        result == Err(Refusal::Invalid)
    } else {
        match result {
            Ok(next) => next.admissions == input.admissions + 1
                && same_record(input, &ReleasedLaneRecord { admissions: input.admissions, ..next }),
            _ => false,
        }
    }
}

pub open spec fn follow_release(input: &ReleasedLaneRecord, frozen: bool, result: Result<ReleasedLaneRecord, Refusal>) -> bool {
    if input.frozen != frozen && input.revision == u64::MAX { result == Err(Refusal::Invalid) }
    else {
        match result {
            Ok(next) => {
                &&& next.frozen == frozen
                &&& next.revision == input.revision + if input.frozen == frozen { 0int } else { 1int }
                &&& same_record(input, &ReleasedLaneRecord { revision: input.revision, frozen: input.frozen, ..next })
            },
            _ => false,
        }
    }
}

pub open spec fn freeze_release(input: &ReleasedLaneRecord, result: Result<ReleasedLaneRecord, Refusal>) -> bool {
    follow_release(input, true, result)
}

pub open spec fn enable_release(input: &ReleasedLaneRecord, result: Result<ReleasedLaneRecord, Refusal>) -> bool {
    follow_release(input, false, result)
}

pub open spec fn clear_release(input: &ReleasedLaneRecord, result: Result<ReleasedLaneRecord, Refusal>) -> bool {
    if !input.frozen { result == Err(Refusal::Stale) }
    else if input.revision == u64::MAX { result == Err(Refusal::Invalid) }
    else {
        match result {
            Ok(next) => same_authority(input,&next) && next.candidate.is_none() && next.revision == input.revision + 1,
            _ => false,
        }
    }
}

pub open spec fn release_settlement(input: &ReleasedLaneRecord, observation_id: &str, state: CandidateState,
    result: Result<ReleasedLaneRecord, Refusal>) -> bool {
    if input.frozen { result == Err(Refusal::Frozen) }
    else if input.candidate.is_none() || (input.candidate->Some_0).observation_id@ != observation_id@ {
        result == Err(Refusal::Stale)
    } else if input.revision == u64::MAX { result == Err(Refusal::Invalid) }
    else {
        match result {
            Ok(next) => same_authority(input,&next) && next.revision == input.revision + 1
                && candidates_match(next.candidate, Some(CandidateRelease { state, ..input.candidate->Some_0 })),
            _ => false,
        }
    }
}

pub open spec fn observe_release(input: &ReleasedLaneRecord, image: String, observation: String, at: &str,
    result: Result<ReleasedLaneRecord, Refusal>) -> bool {
    let unchanged = if input.candidate.is_some() {
        image@ == (input.candidate->Some_0).image@ && image@ != input.active.image@
    } else {
        image@ == input.active.image@
    };
    if input.frozen { result == Err(Refusal::Frozen) }
    else if unchanged {
        match result { Ok(next) => same_record(input,&next), _ => false }
    } else if input.revision == u64::MAX || input.active.revision == 0 || !pinned_text(input.active.image@)
        || (image@ != input.active.image@ && (!pinned_text(image@) || observation@.len() == 0)) {
        result == Err(Refusal::Invalid)
    } else {
        match result {
            Ok(next) => {
                &&& same_authority(input,&next)
                &&& next.revision == input.revision + 1
                &&& if image@ == input.active.image@ { next.candidate.is_none() } else {
                    next.candidate.is_some() && candidate_view(next.candidate->Some_0)
                        == (image@, observation@, state_view(CandidateState::Preparing), at@)
                }
            },
            _ => false,
        }
    }
}

pub open spec fn promote_release(input: &ReleasedLaneRecord, evidence: &PromotionEvidence, at: &str,
    result: Result<(ReleasedLaneRecord, ReleasedTransition), Refusal>) -> bool {
    let candidate = input.candidate->Some_0;
    if input.frozen { result == Err(Refusal::Frozen) }
    else if input.revision != evidence.lane_revision { result == Err(Refusal::Stale) }
    else if input.candidate.is_none() { result == Err(Refusal::NotReady) }
    else if candidate.image@ != evidence.image@ || candidate.observation_id@ != evidence.observation_id@ {
        result == Err(Refusal::Stale)
    } else if !(candidate.state is Ready) { result == Err(Refusal::NotReady) }
    else if input.active.revision == u64::MAX || input.revision == u64::MAX || !pinned_text(candidate.image@) {
        result == Err(Refusal::Invalid)
    } else {
        match result {
            Ok((next, change)) => {
                &&& next.lane == input.lane && next.frozen == input.frozen && next.admissions == input.admissions
                &&& next.revision == input.revision + 1 && next.active.revision == input.active.revision + 1
                &&& next.active.image@ == candidate.image@ && next.active.promoted_at@ == at@
                &&& next.candidate.is_none()
                &&& change.lane == input.lane
                &&& change.from_revision == input.active.revision && change.to_revision == next.active.revision
                &&& change.from_image@ == input.active.image@ && change.to_image@ == candidate.image@
                &&& change.observation_id@ == candidate.observation_id@ && change.at@ == at@
            },
            _ => false,
        }
    }
}

pub open spec fn release_bootstrap(lane: ReleasedLane, image: String, at: &str, result: Result<ReleasedLaneRecord, Refusal>) -> bool {
    if !pinned_text(image@) { result == Err(Refusal::Invalid) } else {
        match result {
            Ok(next) => next.lane == lane && next.frozen && next.revision == 1 && next.admissions == 0
                && next.candidate.is_none() && active_view(next.active) == (image@, 1u64, at@),
            _ => false,
        }
    }
}
}
