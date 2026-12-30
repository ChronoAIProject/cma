mod lifecycle_command_origin_cases {
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::lifecycle_command_origin::*;
use vstd::prelude::*;

verus! {

pub fn check_origin_fields(origin: LifecycleCommandOrigin<'_>, sandbox: &str, lease: &ActiveOpLease) {
    let allowed = lifecycle_command_origin_matches(origin, sandbox, lease);
    if allowed {
        let ghost facts = lease_facts(lease);
        assert(origin.sandbox@ == sandbox@ && origin.operation@ == facts.0);
        assert(origin.kind as u8 == facts.1 as u8);
        assert(origin.fence == match facts.3 { Some(fence) => fence, None => facts.2 });
    }
}

pub fn check_pause_transfer(settled: &ActiveOpLease, revive: &ActiveOpLease)
    requires
        lease_facts(settled) == ("pause"@, MajorOpKind::PauseSandbox, 12u64, Some(11u64), "successor"@, 20i64, 73i64, OpExecPhase::Executing),
        lease_facts(revive) == ("revive"@, MajorOpKind::ReviveSandbox, 13u64, None, "successor"@, 27i64, 83i64, OpExecPhase::Executing),
{
    let origin = LifecycleCommandOrigin { sandbox: "sandbox", operation: "pause", fence: 11, kind: MajorOpKind::PauseSandbox };
    let current = lifecycle_command_origin_matches(origin, "sandbox", settled);
    assert(current); // checks lifecycle_command_origin_result with check_pause_transfer in a_pause_message_keeps_its_origin_through_takeover
    let transferred = transfer_pause_command(origin, "sandbox", settled, revive);
    assert(transferred is Some); // checks transfer_pause_command_result with check_pause_transfer in a_pause_message_keeps_its_origin_through_takeover
    assert(transferred->Some_0.operation@ == "revive"@);
    assert(transferred->Some_0.fence == 13 && transferred->Some_0.kind is ReviveSandbox);
    let wrong = LifecycleCommandOrigin { sandbox: "sandbox", operation: "pause", fence: 12, kind: MajorOpKind::PauseSandbox };
    let wrong = transfer_pause_command(wrong, "sandbox", settled, revive);
    assert(wrong is None);
    proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); reveal_strlit("pause"); reveal_strlit("revive"); }
    let foreign = lifecycle_command_origin_matches(origin, "foreign", settled);
    assert(!foreign);
}

pub fn check_trigger_parking() {
    let held = TriggerLease { agent: "agent", command: "trigger", holder: "worker", fence: 11, until: "expiry" };
    let another = TriggerLease { command: "other", ..held };
    let renewed = TriggerLease { until: "later", ..held };
    proof { reveal_strlit("trigger"); reveal_strlit("other"); reveal_strlit("expiry"); reveal_strlit("later"); }
    let command = TriggerCommand { id: "trigger", order: 4, revision: 7, lease: Some(held) };
    let exact = trigger_parking(command, Some(TriggerLane { last_order: 4, lease: Some(held) }));
    assert(exact == TriggerParking::Park { revision: 8, clear_lane: true }); // checks trigger_parking_result with check_trigger_parking in trigger_parking_distinguishes_other_and_mismatched_lane_custody
    let preserved = trigger_parking(command, Some(TriggerLane { last_order: 4, lease: Some(another) }));
    assert(preserved == TriggerParking::Park { revision: 8, clear_lane: false });
    let changed = trigger_parking(command, Some(TriggerLane { last_order: 4, lease: Some(renewed) }));
    assert(changed is Conflict);
    let unknown = trigger_parking(command, Some(TriggerLane { last_order: 3, lease: Some(held) }));
    assert(unknown is Conflict);
    let capped = trigger_parking(TriggerCommand { revision: i64::MAX as u64, ..command }, Some(TriggerLane { last_order: 4, lease: Some(held) }));
    assert(capped is RevisionOverflow);
}

}
}
