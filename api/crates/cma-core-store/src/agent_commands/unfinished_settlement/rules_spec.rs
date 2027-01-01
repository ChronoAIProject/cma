verus! {
    pub open spec fn settlement_cutoff_rule(readable_time: bool, cutoff: u64, last_seq: u64, in_turn: bool, valid: bool) -> bool {
        valid <==> {
            &&& readable_time
            &&& last_seq <= cutoff
            &&& in_turn ==> last_seq < cutoff
        }
    }

    pub open spec fn settled_agent_rule(
        stored: AgentIdentity<'_>, interrupted: AgentIdentity<'_>, last_seq: u64, cutoff: u64, in_turn: bool, settled: bool,
    ) -> bool {
        settled <==> {
            &&& stored.owner@ == interrupted.owner@
            &&& stored.sandbox@ == interrupted.sandbox@
            &&& stored.created_at@ == interrupted.created_at@
            &&& last_seq == cutoff
            &&& !in_turn
        }
    }

    pub open spec fn command_cutoff_rule(admitted: u64, dispatched: Option<u64>, cutoff: u64, inside: bool) -> bool {
        inside <==> admitted <= cutoff && (dispatched matches Some(sequence) ==> sequence <= cutoff)
    }

    pub open spec fn unfinished_kind_rule(status: &str, kind: Option<UnfinishedKind>) -> bool {
        kind == if status@ == "admitted"@ {
            Some(UnfinishedKind::Admitted)
        } else if status@ == "pending_startup"@ {
            Some(UnfinishedKind::PendingStartup)
        } else if status@ == "queued"@ {
            Some(UnfinishedKind::Queued)
        } else if status@ == "in_progress"@ || status@ == "running"@ || status@ == "waiting_action"@ {
            Some(UnfinishedKind::Running)
        } else {
            None::<UnfinishedKind>
        }
    }

    pub open spec fn first_message_interruption_rule(turn: Option<u64>, first_turn: Option<u64>, failed: bool, interrupted: bool) -> bool {
        interrupted <==> turn is Some && first_turn == turn && failed
    }

    pub open spec fn lane_lease_end_rule(held_for: Option<&str>, command: &str, ends: bool) -> bool {
        ends <==> (held_for is Some && held_for->0@ == command@)
    }

    pub open spec fn budgeted_turn_rule(stored: BudgetedTurn<'_>, interrupted: BudgetedTurn<'_>, names: bool) -> bool {
        names <==> {
            &&& stored.owner@ == interrupted.owner@
            &&& stored.agent@ == interrupted.agent@
            &&& stored.turn == interrupted.turn
            &&& stored.generation == interrupted.generation
        }
    }

    pub open spec fn same_number_rule(left: Option<u64>, right: Option<u64>, same: bool) -> bool {
        same <==> left == right
    }
}
