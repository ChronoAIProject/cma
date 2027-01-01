verus! {

pub open spec fn captured_owner_result(serving: bool, same_owner: bool, current: bool, captured: bool) -> bool {
    captured <==> serving && same_owner && current
}

pub open spec fn captured_owner_holds_result(same_authority: bool, current: bool, holds: bool) -> bool {
    holds <==> same_authority && current
}

pub open spec fn readable_receivers_result(contained: bool, current: bool, readable: bool) -> bool {
    readable <==> contained && current
}

pub open spec fn requested_owner_result(
    member: &str, held: OwnerIdentity<'_>, requested: OwnerIdentity<'_>, names: bool,
) -> bool {
    names <==> requested.instance_id@ == member@ && crate::ownership::owner_identity_result(held, requested, true)
}

pub open spec fn owner_digests_result(
    held_agent: &[u8; 32], held_owner: &[u8; 32], selected_agent: &[u8; 32], selected_owner: &[u8; 32], names: bool,
) -> bool {
    names <==> held_agent@ =~= selected_agent@ && held_owner@ =~= selected_owner@
}

pub open spec fn ended_receiver_result(outcome: ReceiverCancellation, ended: bool) -> bool {
    ended <==> outcome is CancelledWhileLive
}

pub open spec fn only_registered(registered: Seq<bool>, index: int) -> bool {
    0 <= index < registered.len() && registered[index]
        && forall|other: int| 0 <= other < registered.len() && #[trigger] registered[other] ==> other == index
}

pub open spec fn sole_registered_result(registered: Seq<bool>, sole: Option<usize>) -> bool {
    &&& (sole matches Some(first) ==> only_registered(registered, first as int))
    &&& (sole is None ==> forall|i: int| 0 <= i < registered.len() ==> !#[trigger] only_registered(registered, i))
}

pub open spec fn requested_receiver_result(
    registered: bool, digest: &[u8; 32], selected: &[u8; 32], requested: bool,
) -> bool {
    requested <==> registered && digest@ =~= selected@
}

pub open spec fn sole_receiver_result<Receiver>(
    first: Option<Receiver>, more: bool, sole: Option<Receiver>,
) -> bool {
    &&& (more ==> sole is None)
    &&& (!more ==> sole == first)
}

pub open spec fn armed_fault_result(current: bool, held: bool, arm: bool) -> bool {
    arm <==> current && !held
}

pub open spec fn activation_start_result(
    draining: bool, failed: bool, registered: bool, serving: bool, start: ActivationStart,
) -> bool {
    &&& (start is Register <==> !draining && !failed && !registered)
    &&& (start is AlreadyActive <==> !draining && !failed && registered && serving)
}

pub open spec fn shutdown_settlement_result(draining: bool, may: bool) -> bool {
    may <==> draining
}

pub open spec fn retirement_end_result<Settled>(
    result: Result<Settled, OwnershipError>, end: RetirementEnd<Settled>,
) -> bool {
    &&& (result matches Ok(settled) ==> end == RetirementEnd::Settled(settled))
    &&& (result matches Err(error) ==> end == if error is Unavailable { RetirementEnd::<Settled>::Pending(error) } else { RetirementEnd::<Settled>::Refused(error) })
}

pub open spec fn quarantine_result(receiver_failed: bool, error: OwnershipError, quarantined: bool) -> bool {
    quarantined <==> receiver_failed || !(error is Unavailable)
}

pub open spec fn batch_maintenance_result(requested: bool, supported: bool, runs: bool) -> bool {
    runs <==> requested && supported
}

pub open spec fn polled_acquisitions_result(draining: bool, admitted: bool, polled: bool) -> bool {
    polled <==> !draining && admitted
}

pub open spec fn poll_end_result(finished: Result<(), OwnershipError>, end: Result<(), OwnershipError>) -> bool {
    &&& (end is Ok <==> (finished matches Err(error) ==> error is Unavailable))
    &&& (end is Err ==> end == finished)
}

pub open spec fn asked_expiry_result(draining: bool, expired: bool, may: bool) -> bool {
    may <==> draining && expired
}

pub open spec fn expiry_answer_result(answer: Result<bool, OwnershipError>, next: ExpiryAnswer) -> bool {
    &&& (next is Confirmed <==> answer == Ok::<bool, OwnershipError>(true))
    &&& (answer matches Err(error) ==> next == ExpiryAnswer::Refuse(error))
    &&& (next is Refuse ==> answer is Err)
}

pub open spec fn digest_owner_result(
    serving: bool, own: bool, named: bool, current: bool, holds: bool,
) -> bool {
    holds <==> serving && own && named && current
}

}
