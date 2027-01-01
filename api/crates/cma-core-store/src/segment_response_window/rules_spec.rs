verus! {
    pub open spec fn bound_response_lineage_rule(bound_agent: &str, requested: Lineage, snapshot: Lineage) -> bool {
        let original = (requested.agent@, requested.created_at@, requested.owner@, requested.workspace@,
            requested.sandbox@, requested.worktree@, requested.creation_worktree@);
        let observed = (snapshot.agent@, snapshot.created_at@, snapshot.owner@, snapshot.workspace@,
            snapshot.sandbox@, snapshot.worktree@, snapshot.creation_worktree@);
        bound_agent@ == requested.agent@ && observed == original
    }

    pub open spec fn response_window_plan_rule(
        verified_prefix: bool, turn: Option<u64>, head: u64, distance: u64, result: WindowPlan,
    ) -> bool {
        match result {
            WindowPlan::Untrusted => !verified_prefix,
            WindowPlan::HeaderOnly => verified_prefix && turn.is_none(),
            WindowPlan::Conflict => verified_prefix && turn.is_some() && (turn.unwrap() == 0 || head < turn.unwrap()),
            WindowPlan::Read { turn: start, after, limit } => verified_prefix && turn == Some(start)
                && after as int + 1 == start as int && start <= limit <= head
                && limit as int <= start as int + distance as int
                && (limit == head || limit as int == start as int + distance as int),
        }
    }

    pub open spec fn response_window_end_rule(
        next_turn: Option<u64>, limit: u64, head: u64, result: Option<u64>,
    ) -> bool {
        match next_turn {
            Some(found) => result == Some(found),
            None => (limit == head && result == Some(head)) || (limit != head && result.is_none()),
        }
    }

    pub open spec fn response_window_witness_rule(
        turn: u64, modelled_first: Option<u64>, next_turn: Option<u64>, last_turn: Option<u64>,
        result: WindowWitness,
    ) -> bool {
        &&& ((result == WindowWitness::MissingModel) <==> (modelled_first != Some(turn)))
        &&& ((result == WindowWitness::Verified) <==> (modelled_first == Some(turn)
            && (next_turn.is_none() || next_turn == last_turn)))
    }

    // The selection is asked only when the reader is on. It then has one answer.
    #[verifier::prophetic]
    pub open spec fn window_selection_answers_once<F: FnOnce() -> bool>(bounded: bool, selected: F) -> bool {
        bounded ==> forall |one: bool, other: bool|
            #[trigger] selected.ensures((), one) && #[trigger] selected.ensures((), other) ==> one == other
    }

    #[verifier::prophetic]
    pub open spec fn response_window_gate_rule<F: FnOnce() -> bool>(bounded: bool, selected: F, open: bool) -> bool {
        if open { bounded && selected.ensures((), true) } else { !bounded || selected.ensures((), false) }
    }
}
