verus! {
    pub open spec fn same_window_rule(window: &str, window_created_at: &str, agent: &str, created_at: &str, same: bool) -> bool {
        same <==> window_created_at@ == created_at@ && window@ == agent@
    }

    pub open spec fn turn_command_rule(saved: Dispatched<'_>, seen: StartedTurn<'_>, own: bool) -> bool {
        own <==> {
            &&& saved.work is Message
            &&& super::reading_rules::same_holder_rule(saved.holder, seen.holder, true)
            &&& saved.command@ == seen.command@ && saved.claimed_command@ == seen.command@
            &&& saved.claimed_agent@ == seen.holder.agent@
            &&& saved.turn == seen.turn && seen.turn == seen.sequence
            &&& saved.fenced_at@ == seen.appended_at@
        }
    }

    pub open spec fn steering_command_rule(saved: Dispatched<'_>, seen: SteeringMessage<'_>, own: bool) -> bool {
        own <==> {
            &&& saved.work is Steer && saved.response is None
            &&& super::reading_rules::same_holder_rule(saved.holder, seen.holder, true)
            &&& saved.claimed_command@ == saved.command@ && saved.claimed_agent@ == seen.holder.agent@
            &&& saved.operation == seen.operation
            &&& saved.turn < saved.operation && saved.target_turn == Some(saved.turn)
            &&& saved.fenced_at@ == seen.appended_at@
        }
    }

    pub open spec fn logs_phase_rule(completed: bool, phase: &str, logged: bool) -> bool {
        logged <==> completed || phase@ == "total"@
    }

    pub open spec fn lower_hex(byte: u8) -> bool {
        48 <= byte <= 57 || 97 <= byte <= 102
    }

    pub open spec fn observation_hash_rule(hash: &[u8], valid: bool) -> bool {
        valid <==> hash@.len() == 64 && forall|n: int| 0 <= n < hash@.len() ==> #[trigger] lower_hex(hash@[n])
    }
}
