verus! {

pub open spec fn ready_start_rule(stop_asked: bool, live: bool, continues: bool) -> bool {
    continues <==> live && !stop_asked
}

pub open spec fn ready_claim_rule(operation: bool, receiver: bool, held: bool) -> bool {
    held <==> operation && receiver
}

pub open spec fn ready_record_rule(same: bool, titled: bool, accepted: bool) -> bool {
    accepted <==> same || titled
}

pub open spec fn ready_waiting_rule(same: bool, admitted: bool, pending: bool, hold: bool, waits: bool) -> bool {
    waits <==> same && hold && (admitted ==> pending)
}

}
