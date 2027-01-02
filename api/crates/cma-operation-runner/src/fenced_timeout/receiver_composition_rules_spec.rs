verus! {

pub open spec fn receiver_confirmation_plan_result<C,R,E>(observed: ReceiverConfirmationObservation<C,R,E>, result: ReceiverConfirmationPlan<C,R,E>) -> bool {
    match observed {
        ReceiverConfirmationObservation::Prepared(prepared) =>
            (result is ReadPrepared <==> prepared) && (result is ReadOrdinary <==> !prepared),
        ReceiverConfirmationObservation::Committed { prepared, observed } => match observed {
            Ok(Some(committed)) =>
                (result == ReceiverConfirmationPlan::ReadFresh(committed) <==> prepared)
                && (result == ReceiverConfirmationPlan::ReadInitial(committed) <==> !prepared),
            Ok(None) => result is Absent,
            Err(error) => result == ReceiverConfirmationPlan::Failed(error),
        },
        ReceiverConfirmationObservation::Initial { committed, observed } => match observed {
            Ok(Some(receiver)) => result == ReceiverConfirmationPlan::Confirmed(receiver, committed),
            Ok(None) => result == ReceiverConfirmationPlan::ReadFresh(committed),
            Err(error) => result == ReceiverConfirmationPlan::Failed(error),
        },
        ReceiverConfirmationObservation::Fresh { committed, observed } => match observed {
            Ok(Some(receiver)) => result == ReceiverConfirmationPlan::Confirmed(receiver, committed),
            Ok(None) => result is Absent,
            Err(error) => result == ReceiverConfirmationPlan::Failed(error),
        },
    }
}

pub open spec fn scoped_receiver_plan_result<S,R,E>(observed: ScopedReceiverObservation<S,R,E>, result: ScopedReceiverPlan<S,R,E>) -> bool {
    match observed {
        ScopedReceiverObservation::Scope(scope) => match scope {
            Some(scope) => result == ScopedReceiverPlan::ReadPrepared(scope),
            None => result is Absent,
        },
        ScopedReceiverObservation::Prepared { scope, prepared } =>
            result == (ScopedReceiverPlan::Confirm { scope, bind_placement: prepared }),
        ScopedReceiverObservation::Confirmed { scope, prepared, observed } => match observed {
            Ok(Some(receiver)) => result == (ScopedReceiverPlan::Send { scope, receiver, arm: prepared }),
            Ok(None) => result is Absent,
            Err(error) => result == ScopedReceiverPlan::Failed(error),
        },
    }
}

}
