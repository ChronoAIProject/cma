use cma_sandbox_domain::{connection_recovery::*, lease::MajorOpKind, status::AgentStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn only_a_quiet_or_running_turn_reattaches() {
    let ready = ReattachAgent {
        status: AgentStatus::Ready, conversation: Some(ConversationText { bytes: 512, trimmed_bytes: 1 }),
        runtime_generation: Some(1), stop_requested: false, operation_fence: 7, lease: None };
    let turn = ReattachLease { kind: MajorOpKind::Turn, phase: OpExecPhase::Executing, fence: 7 };
    let quiet = agent_reattaches(&ready);
    let running = agent_reattaches(&ReattachAgent { lease: Some(turn), status: AgentStatus::Working, ..ready });
    let old = agent_reattaches(&ReattachAgent { lease: Some(ReattachLease { fence: 6, ..turn }), ..ready });
    let rollback = agent_reattaches(&ReattachAgent { lease: Some(ReattachLease { phase: OpExecPhase::FencingRollback, ..turn }), ..ready });
    let stop = agent_reattaches(&ReattachAgent { lease: Some(ReattachLease { kind: MajorOpKind::StopAgent, ..turn }), ..ready });
    let asked = agent_reattaches(&ReattachAgent { stop_requested: true, ..ready });
    let starting = agent_reattaches(&ReattachAgent { status: AgentStatus::Starting, ..ready });
    let blank = agent_reattaches(&ReattachAgent { conversation: Some(ConversationText { bytes: 3, trimmed_bytes: 0 }), ..ready });
    let long = agent_reattaches(&ReattachAgent { conversation: Some(ConversationText { bytes: 513, trimmed_bytes: 513 }), ..ready });
    let unnamed = agent_reattaches(&ReattachAgent { conversation: None, ..ready });
    let first = agent_reattaches(&ReattachAgent { runtime_generation: Some(0), ..ready });
    let unbound = agent_reattaches(&ReattachAgent { runtime_generation: None, ..ready });
    assert(quiet && running && !old && !rollback && !stop && !asked && !starting && !blank && !long && !unnamed && !first && !unbound); // checks agent_reattach_rule with connection_recovery_client::only_a_quiet_or_running_turn_reattaches in connection_recovery_cases::only_a_quiet_or_running_turn_reattaches
}

}
