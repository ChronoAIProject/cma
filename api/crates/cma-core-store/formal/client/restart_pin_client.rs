use cma_core_store::{
    agent_control_attempt::rules::Completion, agent_control_transaction::restart_pin::rules::*,
};
use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

fn only_the_request_of_the_running_restart_is_pinned() {
    proof { reveal_strlit("agent"); reveal_strlit("other"); }
    let lease = LeaseObservation { id: "operation", kind: MajorOpKind::RestartAgent, fence: 9, owner: "member", until_ms: 12_000, deadline_ms: 60_000, phase: OpExecPhase::Executing, origin: 8 };
    let request = PinRequest { authority: 9, payload_agent: "agent", attached_agent: "agent" };
    let admitted = pin_admitted(&lease, "agent", &request);
    let stop = pin_admitted(&LeaseObservation { kind: MajorOpKind::StopAgent, ..lease }, "agent", &request);
    let rollback = pin_admitted(&LeaseObservation { phase: OpExecPhase::FencingRollback, ..lease }, "agent", &request);
    let earlier = pin_admitted(&lease, "agent", &PinRequest { authority: 8, ..request });
    let payload = pin_admitted(&lease, "agent", &PinRequest { payload_agent: "other", ..request });
    let attachment = pin_admitted(&lease, "agent", &PinRequest { attached_agent: "other", ..request });
    let both = pin_admitted(&lease, "other", &request);
    assert(admitted && !stop && !rollback && !earlier && !payload && !attachment && !both); // checks restart_pin_request_rule with restart_pin_client::only_the_request_of_the_running_restart_is_pinned in restart_pin::only_the_request_of_an_executing_restart_is_pinned
}

fn an_effect_goes_only_to_the_same_runtime() {
    proof { reveal_strlit("sandbox"); reveal_strlit("home"); reveal_strlit("boot"); reveal_strlit("other"); }
    let source = EffectRuntime { sandbox: "sandbox", generation: 3, home: "home", boot: "boot" };
    let same = same_runtime(&source, &source);
    let sandbox = same_runtime(&EffectRuntime { sandbox: "other", ..source }, &source);
    let generation = same_runtime(&EffectRuntime { generation: 4, ..source }, &source);
    let home = same_runtime(&EffectRuntime { home: "other", ..source }, &source);
    let boot = same_runtime(&EffectRuntime { boot: "other", ..source }, &source);
    assert(same && !sandbox && !generation && !home && !boot); // checks restart_pin_runtime_rule with restart_pin_client::an_effect_goes_only_to_the_same_runtime in restart_pin::each_choice_around_a_pinned_effect_has_its_own_answer
}

fn an_unanswered_effect_is_read_back() {
    let unchanged = pin_end(Completion::<(), u8, u8, u8>::Unchanged(()));
    let committed = pin_end(Completion::<(), u8, u8, u8>::Committed(7));
    let dated = pin_end(Completion::<(), u8, u8, u8>::Unknown { write: 7, error: 1, operation_time: Some(3) });
    let undated = pin_end(Completion::<(), u8, u8, u8>::Unknown { write: 7, error: 1, operation_time: None });
    assert(unchanged is Unpinned && committed == PinEnd::<u8, u8>::Pinned(7) && dated == PinEnd::<u8, u8>::ReadBack { write: 7, error: 1 } && undated == dated); // checks restart_pin_end_rule with restart_pin_client::an_unanswered_effect_is_read_back in restart_pin::each_choice_around_a_pinned_effect_has_its_own_answer
}

}
