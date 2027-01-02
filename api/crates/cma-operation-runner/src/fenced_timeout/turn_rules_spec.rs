verus! {

pub open spec fn turn_claim_window_result(
    now: Option<u64>, lease_end: Option<u64>, deadline: Option<u64>, window: ClaimWindow,
) -> bool {
    let live = deadline is None || now is None || now.unwrap() < deadline.unwrap();
    let fits = lease_end is None || deadline is None || lease_end.unwrap() < deadline.unwrap();
    match window {
        ClaimWindow::Expired => !live,
        ClaimWindow::QueueDeadline => live && !fits,
        ClaimWindow::LeaseDeadline => live && fits,
    }
}

pub open spec fn turn_binding_result(
    binding: ControlBinding<'_>, control: ControlRecord<'_>, source: SourceRecord<'_>, valid: bool,
) -> bool {
    let control_key = control.command@ == binding.command@ && control.response is None;
    let owner = match (source.owner, control.owner) {
        (TurnOwner::Person(a), TurnOwner::Person(b)) => a@ == b@,
        (TurnOwner::Organization(a), TurnOwner::Organization(b)) => a@ == b@,
        _ => false,
    };
    let source_key = source.message && source.command@ == binding.response_command@
        && source.command@ != binding.command@ && source.command@.len() > 0
        && source.agent@ == control.agent@
        && (source.response matches Some(id) && id@ == binding.response@);
    let turn = Some(binding.turn);
    let turns = source.dispatched_turn == turn && control.target == turn
        && (control.dispatched_turn is None || control.dispatched_turn == turn);
    valid <==> control_key && source_key && turns && owner
}

pub open spec fn turn_send_result(
    dispatch: TurnDispatch<'_>, current: TurnSnapshot<'_>, allowed: bool,
) -> bool {
    let live = current.agent_live && current.parent_active && !current.capturing && !current.stop_requested;
    let address = current.agent@ == dispatch.agent@
        && (current.conversation matches Some(id) && id@ == dispatch.conversation@)
        && current.generation == Some(dispatch.generation) && current.turn == Some(dispatch.turn);
    let custody = current.operation matches Some(op) && op.dispatch_fenced
        && op.sequence == dispatch.operation && Some(op.turn) == current.turn
        && Some(op.generation) == current.generation;
    allowed <==> live && address && custody
}

pub open spec fn turn_bind_result(proposed: ProposedBind<'_>, step: BindDecision) -> bool {
    let op = proposed.operation;
    let next = proposed.last_sequence as int + 1;
    let fits = next <= u64::MAX;
    let successor = next == op.sequence;
    let same_generation = proposed.mutation_generation == op.generation;
    let fenced = op.dispatch_fenced && proposed.fenced_at@ == proposed.appended_at@
        && proposed.next_turn == Some(op.turn);
    let on_turn = proposed.target == proposed.next_turn && proposed.target == proposed.current_turn;
    let ready = successor && same_generation && fenced;
    match step {
        BindDecision::Corrupt => !fits,
        BindDecision::WrongGeneration => successor && !same_generation,
        BindDecision::WrongTurn => ready && !on_turn,
        BindDecision::Bind => ready && on_turn && !proposed.starts_turn,
        BindDecision::Conflict => fits && (!successor || (same_generation
            && (!fenced || (on_turn && proposed.starts_turn)))),
    }
}

pub open spec fn turn_settlement_result<C>(
    read: TurnReadback<'_>, attempt: TurnAttempt<C>, step: TurnSettlement<C>,
) -> bool {
    let exact = read.same_receipt && read.key@ == read.expected_key@ && read.turn == read.expected_turn;
    let unbound = exact && !read.terminal && read.dispatch is None;
    let inline = unbound && read.claim is None;
    let unchanged = inline && read.unchanged_record;
    let expired = read.now matches Some(now) && read.deadline matches Some(limit) && limit <= now;
    let owned = unbound && (read.claim matches Some(claim) && read.lease matches Some((held, _))
        && claim.agent@ == held.agent@ && claim.command@ == held.command@
        && claim.holder@ == held.holder@ && claim.fence == held.fence);
    let live = read.lease matches Some((_, Some(end))) && read.now matches Some(now) && now < end;
    let held = owned && live;
    let fresh = unchanged && !expired;
    let retry = attempt is Retry || attempt is RetryAttachment;
    match step {
        TurnSettlement::Corrupt => !exact || ((fresh || held) && attempt is Finished),
        TurnSettlement::Terminal => exact && read.terminal,
        TurnSettlement::Reconcile => exact && !read.terminal && read.dispatch is Some,
        TurnSettlement::Superseded => inline && !unchanged,
        TurnSettlement::StaleClaim => unbound && read.claim is Some && (!owned || (!live && !(expired && read.queued))),
        TurnSettlement::Wait => fresh && retry,
        TurnSettlement::RejectUnclaimed(code) => fresh && (attempt matches TurnAttempt::Reject(c) && code == c),
        TurnSettlement::RejectClaimed(code) => held && (attempt matches TurnAttempt::Reject(c) && code == c),
        TurnSettlement::TimeoutUnclaimed => expired && (unchanged || (owned && !live && read.queued)),
        TurnSettlement::TimeoutClaimed => held && expired && retry,
        TurnSettlement::Release => held && !expired && attempt is Retry,
        TurnSettlement::ReleaseForAttachment => held && !expired && attempt is RetryAttachment,
    }
}

pub open spec fn turn_renewal_result(
    retained: Option<u64>, requested: Option<u64>, revision: u64, step: Renewal,
) -> bool {
    let admissible = retained is None || (requested is Some && requested.unwrap() >= retained.unwrap());
    match step {
        Renewal::Invalid => !admissible,
        Renewal::Corrupt => admissible && revision == u64::MAX,
        Renewal::Extend(next) => admissible && next as int == revision as int + 1,
    }
}

pub open spec fn turn_selection_result(
    observed: Option<SelectedCommand<'_>>, selected: SelectedCommand<'_>, allow: bool,
) -> bool {
    allow <==> (observed is None || (observed matches Some(prior)
        && selected.revision == prior.revision && selected.id@ == prior.id@))
}

pub open spec fn turn_claim_receipt_result(
    expected: ExpectedClaim<'_>, observed: ClaimedTurn<'_>, same_receipt: bool,
    now: Option<u64>, queue_deadline: Option<u64>, step: ClaimReceipt,
) -> bool {
    let issued = same_receipt && !observed.dispatched
        && observed.agent@ == expected.agent@ && observed.holder@ == expected.holder@
        && observed.key@ == expected.key@ && observed.turn == expected.turn
        && observed.revision as int == expected.revision as int + 1;
    let expired = now matches Some(at) && queue_deadline matches Some(end) && at >= end;
    let live = now matches Some(at) && observed.lease_until matches Some(end) && at < end;
    match step {
        ClaimReceipt::Corrupt => !issued,
        ClaimReceipt::SettleTimeout => issued && expired,
        ClaimReceipt::Stale => issued && !expired && !live,
        ClaimReceipt::Drive => issued && !expired && live,
    }
}

}
