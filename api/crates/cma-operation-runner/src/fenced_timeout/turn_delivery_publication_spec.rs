verus! {

pub open spec fn turn_delivery_events_result(
    rollback: TurnPreWriteRollback, events: [Option<TurnDeliveryEvent>; 3],
) -> bool {
    &&& events@[0] == Some(TurnDeliveryEvent::Operation)
    &&& events@[2] == Some(TurnDeliveryEvent::Trigger)
    &&& match events@[1] {
        None => rollback is Skip,
        Some(TurnDeliveryEvent::Rollback(selected)) => !(rollback is Skip) && selected == rollback,
        _ => false,
    }
}

} // verus!
