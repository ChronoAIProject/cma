verus! {
    pub open spec fn ended_interrupt_command_rule(e: CommandEvidence, result: bool) -> bool {
        !result <==> (!e.interrupt || !e.person_owner || e.event_cursor < e.turn || e.event_cursor >= e.operation)
    }

    pub open spec fn ended_interrupt_recheck_rule(blocked: bool, changed_turn: bool, result: bool) -> bool {
        !result <==> (blocked && !changed_turn)
    }

    pub open spec fn ended_interrupt_audit_rule(e: AuditEvidence, result: bool) -> bool {
        !result <==> (!e.dispatch || !e.agent || !e.owner || !e.actor || !e.source || !e.credential
            || e.audit_revision > e.command_revision || !e.command_kind || !e.sandbox)
    }

    pub open spec fn ended_interrupt_target_rule(e: TargetEvidence, result: bool) -> bool {
        !result <==> (!e.same_agent || !e.terminal_agrees || e.dispatch.is_none()
            || e.dispatch.unwrap().0 != e.generation || e.dispatch.unwrap().1 >= e.operation)
    }

    pub open spec fn ended_interrupt_revision_rule(revision: u64, result: Option<u64>) -> bool {
        let successor = revision as int + 1;
        match result {
            Some(next) => next as int == successor,
            None => successor > u64::MAX as int,
        }
    }
}
