verus! {

pub open spec fn receiver_reply_publish_result(renewal_in_flight: bool, publish: bool) -> bool {
    publish <==> !renewal_in_flight
}

pub open spec fn receiver_renewal_completion_result<D>(
    renewed: Option<D>, reply_held: bool, result: ReceiverRenewalCompletion<D>,
) -> bool {
    &&& (result is Stop <==> renewed is None)
    &&& (result is ReleaseReply <==> renewed is Some && reply_held)
    &&& (result matches ReceiverRenewalCompletion::Reschedule(until) ==>
        renewed == Some(until) && !reply_held)
}

}
