verus! {
    pub open spec fn queue_open_rule(rest_ns: Option<i128>, open: bool) -> bool {
        open == (rest_ns matches Some(rest) ==> 0 < rest)
    }

    pub open spec fn names_unpublished_rule(checkpoint: bool, unavailable: bool, unpublished: bool) -> bool {
        unpublished == (checkpoint && unavailable)
    }

    pub open spec fn checkpoint_adopts_rule<G, P>(authority: &Authority<G, P>, writes: bool, adopts: bool) -> bool {
        adopts == (authority is Live && writes)
    }

    pub open spec fn fenced_after_rule(published: bool, after: bool) -> bool {
        after == !published
    }

    pub open spec fn answer_needs_proof_rule(expected: bool, owned: bool, proof: bool) -> bool {
        !proof == (!expected && !owned)
    }

    pub open spec fn setup_turn_rule(turn: SetupTurn, named: bool) -> bool {
        named == (turn.onboarding && turn.setup && turn.starts
            && (turn.first matches Some(first) && turn.active == Some(first)))
    }

    pub open spec fn counted_retry_rule(at: FailedAt, again: bool, counted: Option<CountedRetry>) -> bool {
        counted == if !again {
            None::<CountedRetry>
        } else if at is Opening {
            Some(CountedRetry::Unavailable)
        } else {
            Some(CountedRetry::Conflict)
        }
    }

    pub open spec fn ends_turn(entry: TurnEntry) -> bool {
        entry is Completed || entry is Failed || entry is Interrupted
    }

    pub open spec fn first_turn_end_rule(entries: Seq<TurnEntry>, first: Option<usize>) -> bool {
        match first {
            Some(index) => index < entries.len() && ends_turn(entries[index as int])
                && (forall |i: int| 0 <= i < index ==> !ends_turn(entries[i])),
            None => forall |i: int| 0 <= i < entries.len() ==> !ends_turn(entries[i]),
        }
    }

    pub open spec fn settles_smaller_rule(end: SettlementEnd, smaller: bool) -> bool {
        smaller == (end is Full)
    }
}
