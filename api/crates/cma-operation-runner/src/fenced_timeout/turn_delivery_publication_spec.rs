verus! {

pub open spec fn turn_delivery_events_result(
    rollback: TurnPreWriteRollback, events: [Option<TurnDeliveryEvent>; 3],
) -> bool {
    &&& events@[0] == Some(TurnDeliveryEvent::Operation)
    &&& events@[2] == Some(TurnDeliveryEvent::Trigger)
    &&& ((events@[1] is None) <==> rollback is Skip)
    &&& (rollback is Skip || events@[1] == Some(TurnDeliveryEvent::Rollback(rollback)))
}

} // verus!
