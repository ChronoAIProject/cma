use cma_core_store::operation_rules::restart_ready_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_ready_step() {
    let facts = ReadyFacts {
        fence: Some(ReadyFence::Current), running: Some(Some(&1u8)),
        prepared: Some(&2u8), matched: Some(true), history: Some(Some(&3u8)),
        effect_fenced: true, lineage_fenced: false, settled: None, event_written: false,
    };
    let next = ready_step(&facts);
    assert(next is FenceLineage); // checks restart_settle_step_rule with restart_ready_rules_client::check_ready_step in restart_ready_rules::restart_ready_orders_writes_and_refusals
    let lost = ready_step(&ReadyFacts { matched: Some(false), ..facts });
    assert(lost is Superseded);
    let event = ready_step(&ReadyFacts { lineage_fenced: true, settled: Some(ReadyFence::Current), ..facts });
    assert(event is AppendEvent);
    let committed = ready_step(&ReadyFacts { lineage_fenced: true, settled: Some(ReadyFence::Current), event_written: true, ..facts });
    assert(committed == ReadyStep::<u8, u8, u8>::Published(&2u8, &3u8));
}

pub fn check_running_step() {
    let lease = ReadyLease { renewed: true, held: 11, fence: 11, updated: Some(7), published: Some(6) };
    let lost = running_step(true, true, false, Some(lease));
    assert(lost is Superseded); // checks restart_running_step_rule with restart_ready_rules_client::check_running_step in restart_ready_rules::restart_checks_source_before_lease
    let earlier = running_step(true, true, true, Some(lease));
    assert(earlier is Conflict);
    let equal = running_step(true, true, true, Some(ReadyLease { published: Some(7), ..lease }));
    assert(equal is Running);
}

pub fn check_ready_plan() {
    let refused = ready_plan(false, u64::MAX, 3, 5);
    assert(refused is Conflict); // checks restart_ready_plan_rule with restart_ready_rules_client::check_ready_plan in restart_ready_rules::restart_ready_logs_follow_a_successful_transition
    let overflow = ready_plan(true, u64::MAX - 1, 3, 5);
    assert(overflow is SequenceConflict);
    let accepted = ready_plan(true, 11, 3, 5);
    assert(accepted == ReadyPlan::Publish { opened: 12, ready: 13, incarnation: 3, fence: 5, clear_debt: true });
}

pub fn check_ready_readback() {
    let witness = ReadyWitness {
        agent: "agent", operation: &1u8, finality: &2u8, attachment: &3u8, dispatch: &4u8,
    };
    let checked = ready_readback(witness, Some(true), false);
    assert(checked is VerifyHistory); // checks restart_ready_readback_rule with restart_ready_rules_client::check_ready_readback in restart_ready_rules::restart_ready_readback_needs_exact_history
    let missing = ready_readback(witness, Some(false), true);
    assert(missing is Unconfirmed);
    let read = ready_readback(witness, None, false);
    assert(read matches ReadyReadback::Read { dispatch, status, .. } && dispatch == &4u8 && status@ == "ready"@);
    let settled = ready_readback(witness, Some(true), true);
    assert(settled is Applied);
}

pub fn check_ready_hierarchy(row: ReadyHierarchy<'_>) {
    let ready = ready_hierarchy(row);
    assert(ready ==> !row.stop_requested && row.pinned); // checks restart_ready_hierarchy_rule with restart_ready_rules_client::check_ready_hierarchy in restart_ready_rules::restart_ready_requires_exact_live_hierarchy
}

pub fn check_ready_snapshot() {
    let unknown = ready_snapshot(None::<u64>);
    assert(unknown is Unconfirmed); // checks restart_ready_snapshot_rule with restart_ready_rules_client::check_ready_snapshot in restart_ready_rules::restart_ready_readback_needs_operation_time
    let at = ready_snapshot(Some(17u64));
    assert(at == ReadySnapshot::ReadAt(17));
}

pub fn check_ready_receipt(authority: ReadyAuthority<'_>, receipt: ReadyReceipt<'_>, dispatch: ReadyDispatch<'_>) {
    let applied = ready_receipt(authority, receipt, dispatch);
    assert(applied ==> dispatch.attachment_sealed); // checks restart_ready_receipt_rule with restart_ready_rules_client::check_ready_receipt in restart_ready_rules::restart_ready_requires_its_acknowledged_sealed_dispatch
    assert(applied ==> {
        &&& authority.restart
        &&& authority.executing
        &&& authority.writer > 0
        &&& receipt.writer == authority.writer
        &&& receipt.original == authority.original
        &&& receipt.agent@ == authority.agent@
        &&& receipt.effect@ == authority.effect@
        &&& (receipt.workspace matches Some(id) && id@ == authority.workspace@)
        &&& dispatch.operation@ == authority.operation@
        &&& dispatch.writer == authority.writer
        &&& dispatch.original == receipt.original
        &&& (dispatch.workspace matches Some(id) && id@ == authority.workspace@)
        &&& dispatch.runtime.0@ == receipt.runtime.0@
        &&& dispatch.runtime.1 == receipt.runtime.1
        &&& dispatch.runtime.2@ == receipt.runtime.2@
        &&& dispatch.runtime.3@ == receipt.runtime.3@
        &&& dispatch.effect@ == receipt.effect@
        &&& dispatch.attachment_effect@ == receipt.effect@
    });

    let runtime = ("sandbox", 3, "boot", "home");
    let authority = ReadyAuthority {
        restart: true,
        executing: true,
        writer: 9,
        original: 7,
        agent: "agent",
        workspace: "workspace",
        operation: "restart",
        effect: "reopen",
    };
    let receipt = ReadyReceipt {
        writer: 9,
        original: 7,
        workspace: Some("workspace"),
        agent: "agent",
        effect: "reopen",
        runtime,
    };
    let dispatch = ReadyDispatch {
        operation: "restart",
        writer: 9,
        original: 7,
        workspace: Some("workspace"),
        runtime,
        effect: "reopen",
        attachment_effect: "reopen",
        attachment_sealed: true,
    };
    let accepted = ready_receipt(authority, receipt, dispatch);
    assert(accepted);
}

pub fn check_ready_capture_source() {
    let observed = &17u64;
    let ready = ready_capture_source(RunningStep::Running, observed);
    let reading = ready_capture_source(RunningStep::ReadLease, observed);
    let superseded = ready_capture_source(RunningStep::Superseded, observed);
    let conflict = ready_capture_source(RunningStep::Conflict, observed);
    assert(ready == Some(observed) && reading.is_none() && superseded.is_none() && conflict.is_none()); // checks restart_ready_capture_source_rule with restart_ready_rules_client::check_ready_capture_source in restart_ready_rules::restart_ready_captures_its_transaction_agent
}

}
