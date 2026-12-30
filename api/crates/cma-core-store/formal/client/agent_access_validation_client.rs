use cma_core_store::agent_access_requests::phase::{AgentAccessPhase, DecisionKind};
use cma_core_store::agent_access_requests::record_checks::HeaderIdentity;
use cma_core_store::agent_access_requests::validation::*;
use vstd::prelude::*;

verus! {

pub fn check_record_evidence() {
    proof {
        reveal_strlit("original");
        reveal_strlit("foreign");
        reveal_strlit("created");
        reveal_strlit("updated");
        reveal_strlit("command");
    }
    let input = RecordEvidence {
        id: "request", revision: 1, calculated_id: "request", retry_of: None,
        header: HeaderIdentity {
            body_digest: "digest", expected_digest: "digest",
            agent: "agent", creation_agent: "agent", sandbox: "sandbox", creation_sandbox: "sandbox",
        },
        conversation: &[b'a'], created: "created", updated: "updated",
        phase: AgentAccessPhase::Failed, decision: DecisionKind::None, approval_time: false,
        lease: None, fence: Some(0), pause: false, grant: true, revive: false,
        credential: false, delivered_generation: Some(3), command: Some("command"),
        hot: Some(HotUpdate {
            authority: 2,
            runtime: RuntimeIdentity { boot: Some("original"), id: "runtime", version: "1", generation: Some(3), bound_at: "bound" },
        }),
        delivered_runtime: Some(RuntimeIdentity {
            boot: Some("original"), id: "runtime", version: "1", generation: Some(3), bound_at: "bound",
        }),
        notification: Some(Notification { attempt: 1, revision: 1, turn: None, previous: &[] }),
    };
    let wrong_runtime = record_is_valid(RecordEvidence {
        delivered_runtime: Some(RuntimeIdentity {
            boot: Some("foreign"), id: "runtime", version: "1", generation: Some(3), bound_at: "bound",
        }),
        ..input
    });
    let premature = record_is_valid(RecordEvidence {
        decision: DecisionKind::Approved, approval_time: true, phase: AgentAccessPhase::Updating,
        ..input
    });
    let valid = record_is_valid(input);
    assert(valid && !wrong_runtime && !premature); // checks access_record_evidence_rule with agent_access_validation_client::check_record_evidence in agent_access_worker::access_validation_checks_runtime_and_connection_identity
}

pub fn check_connection_scope() {
    proof { reveal_strlit("github"); reveal_strlit("calendar"); reveal_strlit("sandbox"); }
    let approved = &["github"];
    let exact = connection_scope_is_valid(Some(Connection { service: "github", id: b"key" }), approved, "sandbox", Some(7), Some(("sandbox", 7)));
    let outside = connection_scope_is_valid(Some(Connection { service: "calendar", id: b"key" }), approved, "sandbox", Some(7), None);
    let malformed = connection_scope_is_valid(Some(Connection { service: "github", id: b"key.with.dot" }), approved, "sandbox", Some(7), None);
    let stale = connection_scope_is_valid(Some(Connection { service: "github", id: b"key" }), approved, "sandbox", Some(7), Some(("sandbox", 8)));
    assert(exact && !outside && !malformed && !stale); // checks access_connection_scope_rule with agent_access_validation_client::check_connection_scope in agent_access_worker::access_validation_checks_runtime_and_connection_identity
}

pub fn check_approval_evidence() {
    let exact = Approval { key_bytes: 64, policy: 1, grant: None, replay: false, authority: b"personal:owner" };
    let short = Approval { key_bytes: 63, ..exact };
    let unbound = Approval { policy: 0, ..exact };
    let valid = approval_is_valid(exact, &["github"], &["github"]);
    let wrong_width = approval_is_valid(short, &["github"], &["github"]);
    let wrong_owner = approval_is_valid(unbound, &["github"], &["github"]);
    let reversed = approval_is_valid(exact, &["github"], &["github", "github"]);
    assert(valid && !wrong_width && !wrong_owner && !reversed); // checks access_approval_evidence_rule with agent_access_validation_client::check_approval_evidence in agent_access_worker::access_request_approval_validates_exact_scope
}

}
