verus! {
    /// A row before `end` that was admitted after the restart holds the message order.
    pub open spec fn message_order_held(rows: Seq<QueuedRow>, end: int) -> bool {
        exists |place: int| 0 <= place < end && !(#[trigger] rows[place]).before_restart && rows[place].holds_messages
    }

    pub open spec fn kept_back(rows: Seq<QueuedRow>, place: int) -> bool {
        rows[place].before_restart
            || (rows[place].message && message_order_held(rows, place + 1))
            || !rows[place].ready
    }

    pub open spec fn next_claimable_rule(rows: Seq<QueuedRow>, result: Option<usize>) -> bool {
        match result {
            Some(taken) => {
                &&& taken < rows.len()
                &&& !kept_back(rows, taken as int)
                &&& forall |earlier: int| 0 <= earlier < taken ==> kept_back(rows, earlier)
            },
            None => forall |place: int| 0 <= place < rows.len() ==> kept_back(rows, place),
        }
    }

    pub open spec fn observed_selection_rule(
        observed: Option<CommandPosition<'_>>, selected: CommandPosition<'_>, result: bool,
    ) -> bool {
        result <==> (observed matches Some(row) ==> row.id@ == selected.id@ && row.revision == selected.revision)
    }

    /// The comparison can be asked for every ordered pair and has at most one answer for it.
    #[verifier::prophetic]
    pub open spec fn one_answer<'a, Value: 'a, Same: Fn(&'a Value, &'a Value) -> bool>(same: Same) -> bool {
        &&& forall |left: &'a Value, right: &'a Value| #[trigger] same.requires((left, right))
        &&& forall |left: &'a Value, right: &'a Value, first: bool, second: bool|
            #[trigger] same.ensures((left, right), first) && #[trigger] same.ensures((left, right), second)
                ==> first == second
    }

    #[verifier::prophetic]
    pub open spec fn inline_interrupt_rule<'a, Command, Same: Fn(&'a Command, &'a Command) -> bool>(
        current: &'a Command, observed: &'a Command, same: Same, interrupt: bool, expired: bool, result: bool,
    ) -> bool {
        if result {
            same.ensures((current, observed), true) && interrupt && !expired
        } else {
            same.ensures((current, observed), false) || !interrupt || expired
        }
    }

    pub open spec fn lease_write_rule<At>(change: ClaimChange<At>, result: Option<LeaseWrite<At>>) -> bool {
        match change {
            ClaimChange::Renew { expires_at, expiry, retained } => {
                let kept = retained matches Some(until) ==> (expiry matches Some(next) && next >= until);
                result == if kept { Some(LeaseWrite::Extend(expires_at)) } else { None::<LeaseWrite<At>> }
            },
            ClaimChange::Release | ClaimChange::Reject => result == Some(LeaseWrite::<At>::Clear),
        }
    }

    pub open spec fn parent_fence_rule(
        agent: bool, matched: Option<u64>, parent: Option<bool>, result: ParentFence,
    ) -> bool {
        match result {
            ParentFence::Write => agent && matched.is_none(),
            ParentFence::Find => agent && matched.is_some() && matched != Some(1u64) && parent.is_none(),
            ParentFence::Lost => agent && matched.is_some() && matched != Some(1u64) && parent == Some(true),
            ParentFence::Held => !agent || matched == Some(1u64)
                || (matched.is_some() && parent == Some(false)),
        }
    }

    pub open spec fn interrupt_batch_rule(
        command: Option<u64>, lane: Option<u64>, audited: bool, result: Result<(), BatchRefusal>,
    ) -> bool {
        let both = command == Some(1u64) && lane == Some(1u64);
        match result {
            Ok(()) => both && audited,
            Err(BatchRefusal::Corrupt) => both && !audited,
            Err(BatchRefusal::Conflict) => !both,
        }
    }
}
