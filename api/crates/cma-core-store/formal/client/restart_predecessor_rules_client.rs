use cma_core_store::operation_rules::{
    control_context_rules::ControlIdentity, restart_predecessor_rules::*,
};
use cma_operation_runner::fenced_timeout::restart_custody_rules::{
    RestartAcceptance, RestartRuntime, RestartSource,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};
use vstd::prelude::*;

verus! {

pub fn check_predecessor_stop() {
    proof { reveal_strlit("actual"); reveal_strlit("foreign"); }
    let subject = ControlIdentity {
        agent: "actual", owner: "actual", worktree: "actual", workspace: "actual", sandbox: "actual"
    };
    let good = PredecessorReceipt { target: subject, revision: 7, owner_stop: true };
    let wrong_owner = predecessor_stop(subject, 9, 8, Some(PredecessorReceipt {
        target: ControlIdentity { owner: "foreign", ..subject }, ..good
    }));
    assert(!wrong_owner); // checks predecessor_stop_result with restart_predecessor_rules_client::check_predecessor_stop in restart_predecessor_rules::retained_owner_stop_must_precede_the_restart
    let tie = predecessor_stop(subject, 9, 7, Some(good));
    let future = predecessor_stop(subject, 6, 8, Some(good));
    let wrong_reason = predecessor_stop(subject, 9, 8, Some(PredecessorReceipt { owner_stop: false, ..good }));
    let valid = predecessor_stop(subject, 9, 8, Some(good));
    let absent = predecessor_stop(subject, 9, 8, None);
    assert(!tie && !future && !wrong_reason && valid && absent);
}

pub fn check_consumed_stop() {
    proof { reveal_strlit("original"); reveal_strlit("foreign"); }
    let subject = ControlIdentity {
        agent: "original", owner: "original", worktree: "original", workspace: "original", sandbox: "original"
    };
    let runtime = RestartRuntime { sandbox: "original", generation: 7, home: "original", boot: "original" };
    let stop = RetainedStop {
        agent: "original", workspace: "original", runtime, operation: "original",
        fence: 2, completed_at: "original",
    };
    let numbered = ConsumedStop::Numbered { stop, stopped_seconds: Some(5), completed_seconds: Some(5) };
    let absent = PredecessorClose { operation: None, digest: None };
    let wrong_time = consumed_stop(subject, 7, None, absent,
        ConsumedStop::Numbered { stop, stopped_seconds: Some(4), completed_seconds: Some(5) });
    assert(wrong_time is None); // checks consumed_stop_result with restart_predecessor_rules_client::check_consumed_stop in restart_predecessor_rules::numbered_and_historical_predecessors_use_their_own_witnesses
    let exact = consumed_stop(subject, 7, Some("original"), absent, numbered);
    let mixed = consumed_stop(subject, 7, Some("original"), PredecessorClose {
        operation: Some("original"), digest: None
    }, numbered);
    let wrong_operation = consumed_stop(subject, 7, Some("foreign"), absent, numbered);
    let historical = ConsumedStop::Historical { operation: "original", digest: "original" };
    let close = PredecessorClose { operation: Some("original"), digest: Some("original") };
    let historical_ok = consumed_stop(subject, 7, Some("original"), close, historical);
    let digest_wrong = consumed_stop(subject, 7, Some("original"), PredecessorClose {
        digest: Some("foreign"), ..close
    }, historical);
    let no_receipt = consumed_stop(subject, 7, None, close, historical);
    assert(exact is Some && mixed is None && wrong_operation is None);
    assert(historical_ok is Some && digest_wrong is None && no_receipt is None);
}

pub fn check_predecessor_position() {
    proof { reveal_strlit("conversation"); reveal_strlit("stop"); reveal_strlit("delete"); }
    let row = PredecessorRow {
        revision: 9, conversation: "conversation", trimmed_conversation: "conversation",
        generation: 2, closed_incarnation: 3, restart_incarnation: 4, numbered: true,
    };
    let conversation = Some("conversation");
    let tie = predecessor_position(row, 9, conversation, AgentStatus::Restarting, "stop",
        None, Some(LaterReceipt { operation: "delete", revision: 9 }));
    assert(tie is Refused); // checks predecessor_position_result with restart_predecessor_rules_client::check_predecessor_position in restart_predecessor_rules::present_restart_checks_revision_order_and_standing
    let reuse = predecessor_position(row, 10, conversation, AgentStatus::Restarting, "stop",
        Some(LaterReceipt { operation: "stop", revision: 10 }), None);
    let present = predecessor_position(row, 9, conversation, AgentStatus::Restarting, "stop", None, None);
    let history = predecessor_position(row, 10, conversation, AgentStatus::Restarting, "stop", None, None);
    let wrong = predecessor_position(PredecessorRow { numbered: false, ..row }, 9, conversation,
        AgentStatus::Restarting, "stop", None, None);
    let starting = predecessor_position(PredecessorRow { numbered: false, ..row }, 9, conversation,
        AgentStatus::Starting, "stop", None, None);
    assert(reuse is Refused && present is Present && history is Consistent && wrong is Refused && starting is Consistent);
}

pub fn check_active_and_accepted_predecessor() {
    proof { reveal_strlit("original"); reveal_strlit("foreign"); reveal_strlit("current"); }
    let runtime = RestartRuntime { sandbox: "original", generation: 2, home: "original", boot: "original" };
    let evidence = RetainedStop { agent: "original", workspace: "original", runtime,
        operation: "original", fence: 2, completed_at: "original" };
    let persisted = ActivePredecessor {
        row: PredecessorRow {
            revision: 9, conversation: "original", trimmed_conversation: "original",
            generation: 2, closed_incarnation: 3, restart_incarnation: 4, numbered: true,
        },
        close: PredecessorClose { operation: None, digest: None },
        evidence: Some(evidence), receipt_operation: Some("original"), stopped_seconds: Some(10),
    };
    let accepted = AcceptedPredecessor {
        source: RestartAcceptance {
            agent: "original", worktree: "original", operation: "current", revision: 9,
            next_incarnation: 4, conversation: "original", predecessor: "original",
            stop_agent: "original", stop_workspace: "original", stop_operation: "original",
            stop_fence: 2, stopped_runtime: runtime, qualified_runtime: None,
        },
        trimmed_conversation: "original", completed_at: "original",
        completed_seconds: Some(10), accepted_seconds: Some(10),
    };
    let current = RestartSource {
        agent: "original", workspace: "original", worktree: "original", sandbox: "original",
        conversation: Some("original"), revision: 9, generation: Some(3),
        operation: "current", original_fence: 3, write_fence: 4,
    };
    let wrong_boot = accepted_predecessor_matches(ActivePredecessor {
        evidence: Some(RetainedStop { runtime: RestartRuntime { boot: "foreign", ..runtime }, ..evidence }),
        ..persisted
    }, accepted);
    assert(!wrong_boot); // checks accepted_predecessor_result with restart_predecessor_rules_client::check_active_and_accepted_predecessor in restart_predecessor_rules::acceptance_binds_the_original_numbered_stop
    let wrong_kind = active_predecessor(persisted, AgentStatus::Restarting, MajorOpKind::DeleteAgent, current, accepted);
    assert(!wrong_kind); // checks active_predecessor_result with restart_predecessor_rules_client::check_active_and_accepted_predecessor in restart_predecessor_rules::current_predecessor_requires_a_current_restart_lease
    let exact = active_predecessor(persisted, AgentStatus::Restarting, MajorOpKind::RestartAgent, current, accepted);
    let no_time = accepted_predecessor_matches(persisted, AcceptedPredecessor { accepted_seconds: None, ..accepted });
    let stale = active_predecessor(persisted, AgentStatus::Restarting, MajorOpKind::RestartAgent,
        RestartSource { write_fence: 2, ..current }, accepted);
    assert(exact && !no_time && !stale);
}

}
