verus! {

pub open spec fn cold_publication_receipt_result(
    kind: MajorOpKind, current_fence: u64, original_key: &str,
    reply_fence: u64, reply_key: &str, accepted: bool,
) -> bool {
    accepted <==> (kind is ProvisionSandbox
        && (reply_fence, reply_key@) == (current_fence, original_key@))
}

pub open spec fn cold_home_replay_result(
    marker: ColdHomeMarker, acknowledgement: ColdHomeAck, route: ColdHomeReplay,
) -> bool {
    &&& (route is Observe <==> (!(marker is Other) && acknowledgement is Absent))
    &&& (route is Decode <==> (!(marker is Other) && acknowledgement is Stored))
    &&& (route is VerifyOriginal <==> (marker is SingleSend && acknowledgement is Decoded))
    &&& (route is Accept <==> (marker is SingleSend
        && (acknowledgement matches ColdHomeAck::Qualified(exact) && exact)))
}

pub open spec fn cold_home_grant_result<Row>(
    observed: ColdHomeGrantObservation<Row>, grant: ColdHomeGrant<Row>,
) -> bool {
    match observed {
        ColdHomeGrantObservation::Phase(phase) => {
            &&& (grant is Write <==> phase is Executing)
            &&& (grant is Conflict <==> !(phase is Executing))
        },
        ColdHomeGrantObservation::WriteMatched(matched) => {
            &&& (grant is First <==> matched == 1)
            &&& (grant is ReadExisting <==> matched != 1)
        },
        ColdHomeGrantObservation::Read(row) => {
            &&& (grant is NoGrant <==> row is None)
            &&& (row matches Some(original) ==> grant == ColdHomeGrant::Replay(original))
        },
    }
}

pub open spec fn cold_home_ack_write_result(
    observed: ColdHomeAckObservation, route: ColdHomeAckWrite,
) -> bool {
    let matched = observed matches ColdHomeAckObservation::WriteMatched(count) && count == 1;
    let present = observed matches ColdHomeAckObservation::CustodyFound(found) && found;
    let absent = observed matches ColdHomeAckObservation::CustodyFound(found) && !found;
    &&& (route is Retained <==> matched)
    &&& (route is Conflict <==> present)
    &&& (route is Superseded <==> absent)
}

pub open spec fn cold_roster_publication_result<P, A>(
    declared: usize, observed: ColdRosterObservation<P, A>, action: ColdRosterAction<P, A>,
) -> bool {
    match observed {
        ColdRosterObservation::Revisions(Some(pinned)) => action == ColdRosterAction::Build(pinned),
        ColdRosterObservation::Revisions(None) => {
            &&& (action is Refuse <==> declared != 0)
            &&& (declared == 0 ==> (action matches ColdRosterAction::Publish(rows) && rows@.len() == 0))
        },
        ColdRosterObservation::Slot(index) => {
            &&& (action is UseSlot <==> index <= u16::MAX as usize)
            &&& (action is Refuse <==> index > u16::MAX as usize)
            &&& (action matches ColdRosterAction::UseSlot(slot) ==> slot as int == index as int)
        },
        ColdRosterObservation::Admissions(built) => {
            &&& (action is Publish <==> built@.len() == declared)
            &&& (action is Refuse <==> built@.len() != declared)
            &&& (action matches ColdRosterAction::Publish(rows) ==> rows@ == built@)
        },
    }
}

}
