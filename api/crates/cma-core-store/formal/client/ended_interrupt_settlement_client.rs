use cma_core_store::ended_interrupt_settlement::rules::*;
use vstd::prelude::*;

verus! {
    fn command(e: CommandEvidence) {
        let exact = CommandEvidence {interrupt: true, person_owner: true, event_cursor: 6,
            turn: 6, operation: 7};
        let allowed = accepts_current_command(exact);
        assert(allowed); // checks ended_interrupt_command_rule with ended_interrupt_settlement_client::command in ended_interrupt_settlement::command_requires_owner_turn_and_permitted_recheck
        let late = accepts_current_command(CommandEvidence {event_cursor: 7, ..exact});
        assert(!late);
        let result = accepts_current_command(e);
        assert(result <==> e.person_owner && e.interrupt && e.turn <= e.event_cursor < e.operation);
    }

    fn recheck(blocked: bool, changed_turn: bool) {
        let refused = accepts_recheck(true, false);
        assert(!refused); // checks ended_interrupt_recheck_rule with ended_interrupt_settlement_client::recheck in ended_interrupt_settlement::command_requires_owner_turn_and_permitted_recheck
        let allowed = accepts_recheck(true, true);
        assert(allowed);
        let result = accepts_recheck(blocked, changed_turn);
        assert(result <==> (blocked ==> changed_turn));
    }

    fn dispatch(e: AuditEvidence) {
        let exact = AuditEvidence {dispatch: true, agent: true, owner: true, actor: true, source: true,
            credential: true, audit_revision: 9, command_revision: 9, command_kind: true, sandbox: true};
        let allowed = accepts_audit(exact);
        assert(allowed); // checks ended_interrupt_audit_rule with ended_interrupt_settlement_client::dispatch in ended_interrupt_settlement::audit_must_bind_every_authority_and_precede_or_equal_the_command
        let future = accepts_audit(AuditEvidence {audit_revision: 10, ..exact});
        assert(!future);
        let result = accepts_audit(e);
        assert(result <==> e.dispatch && e.agent && e.owner && e.actor && e.source && e.credential
            && e.audit_revision <= e.command_revision && e.command_kind && e.sandbox);
    }

    fn target(e: TargetEvidence) {
        let exact = TargetEvidence {same_agent: true, terminal_agrees: true,
            dispatch: Some((4, 6)), generation: 4, operation: 7};
        let allowed = accepts_target_response(exact);
        assert(allowed); // checks ended_interrupt_target_rule with ended_interrupt_settlement_client::target in ended_interrupt_settlement::target_requires_an_earlier_dispatch_in_the_same_generation
        let stale = accepts_target_response(TargetEvidence {generation: 5, ..exact});
        assert(!stale);
        let result = accepts_target_response(e);
        assert(result <==> e.same_agent && e.terminal_agrees && e.dispatch.is_some()
            && e.dispatch.unwrap().0 == e.generation && e.dispatch.unwrap().1 < e.operation);
    }

    fn successor(revision: u64) {
        let last = next_revision(u64::MAX - 1);
        assert(last == Some(u64::MAX)); // checks ended_interrupt_revision_rule with ended_interrupt_settlement_client::successor in ended_interrupt_settlement::revision_stops_at_the_last_representable_successor
        let overflow = next_revision(u64::MAX);
        assert(overflow.is_none());
        let result = next_revision(revision);
        assert(result.is_none() <==> revision == u64::MAX);
        if let Some(next) = result { assert(next as int - revision as int == 1); }
    }
}
