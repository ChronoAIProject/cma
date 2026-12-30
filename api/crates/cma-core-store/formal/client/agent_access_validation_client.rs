use cma_core_store::agent_access_requests::owner_authority::{encoded_control_at, PERSONAL_PREFIX};
use cma_core_store::agent_access_requests::phase::AgentAccessPhase;
use cma_core_store::agent_access_requests::record_checks::HeaderIdentity;
use cma_core_store::agent_access_requests::validation::*;
use cma_sandbox_domain::connection_scope::{allowed_name, connection_byte};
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
        phase: AgentAccessPhase::Failed, approval_time: false,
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
    let wrong_runtime = record_validation(RecordEvidence {
        delivered_runtime: Some(RuntimeIdentity {
            boot: Some("foreign"), id: "runtime", version: "1", generation: Some(3), bound_at: "bound",
        }),
        ..input
    }, RequestDecision::Undecided::<u8>);
    let premature = record_validation(RecordEvidence {
        approval_time: true, phase: AgentAccessPhase::Updating,
        ..input
    }, RequestDecision::Approved(23u8));
    let valid = record_validation(input, RequestDecision::Undecided::<u8>);
    let approved = record_validation(RecordEvidence { approval_time: true, ..input },
        RequestDecision::Approved(23u8));
    assert(valid == Ok(None) && wrong_runtime == Err(()) && premature == Err(()) && approved == Ok(Some(23))); // checks access_record_evidence_rule with agent_access_validation_client::check_record_evidence in agent_access_worker::access_validation_checks_runtime_and_connection_identity
}

pub fn check_connection_scope() {
    proof { reveal_strlit("github"); reveal_strlit("calendar"); reveal_strlit("sandbox"); }
    let approved: &[&str] = &["github"];
    let key: &[u8] = &[b'k', b'e', b'y'];
    let dotted: &[u8] = &[b'k', b'e', b'y', b'.'];
    assert(exists |index: int| 0 <= index < approved@.len() && approved@[index]@ == "github"@) by {
        assert(approved@[0]@ == "github"@);
    }
    assert forall |index: int| 0 <= index < key@.len() implies connection_byte(key@[index]) by {
        assert(0 <= index <= 2);
    }
    assert(allowed_name(key@));
    assert(!allowed_name(dotted@)) by {
        if allowed_name(dotted@) {
            assert(connection_byte(dotted@[3]));
            assert(!connection_byte(dotted@[3]));
        }
    }
    assert("github"@ != "calendar"@);
    assert(!exists |index: int| 0 <= index < approved@.len() && approved@[index]@ == "calendar"@) by {
        if exists |index: int| 0 <= index < approved@.len() && approved@[index]@ == "calendar"@ {
            let index = choose |index: int| 0 <= index < approved@.len() && approved@[index]@ == "calendar"@;
            assert(index == 0);
        }
    }
    let exact = connection_scope_is_valid(Some(Connection { service: "github", id: key }), approved, "sandbox", Some(7), Some(("sandbox", 7)));
    let outside = connection_scope_is_valid(Some(Connection { service: "calendar", id: key }), approved, "sandbox", Some(7), None);
    let malformed = connection_scope_is_valid(Some(Connection { service: "github", id: dotted }), approved, "sandbox", Some(7), None);
    let stale = connection_scope_is_valid(Some(Connection { service: "github", id: key }), approved, "sandbox", Some(7), Some(("sandbox", 8)));
    assert(exact && !outside && !malformed && !stale); // checks access_connection_scope_rule with agent_access_validation_client::check_connection_scope in agent_access_worker::access_validation_checks_runtime_and_connection_identity
}

pub fn check_approval_evidence() {
    proof {
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        assert(vstd::utf8::is_ascii_chars("a"@));
        vstd::utf8::is_ascii_chars_encode_utf8("a"@);
        assert(vstd::utf8::encode_utf8("a"@) =~= seq![97u8]);
    }
    let personal: &[u8] = &[b'p', b'e', b'r', b's', b'o', b'n', b'a', b'l', b':', b'o'];
    assert forall |i: int| 0 <= i < personal@.len() implies !encoded_control_at(personal@, i) by {
        assert(0 <= i <= 9);
    }
    assert forall |i: int| 0 <= i < PERSONAL_PREFIX@.len() implies personal@[i] == PERSONAL_PREFIX@[i] by {
        assert(0 <= i <= 8);
    }
    let only: &[&str] = &["a"];
    let duplicate: &[&str] = &["a", "a"];
    assert(!approved_in_order(duplicate@, 1));
    let exact = Approval { key_bytes: 64, policy: 1, grant: None, replay: false, authority: personal };
    let short = Approval { key_bytes: 63, ..exact };
    let unbound = Approval { policy: 0, ..exact };
    let valid = approval_is_valid(exact, only, only);
    let wrong_width = approval_is_valid(short, only, only);
    let wrong_owner = approval_is_valid(unbound, only, only);
    let reversed = approval_is_valid(exact, only, duplicate);
    assert(valid && !wrong_width && !wrong_owner && !reversed); // checks access_approval_evidence_rule with agent_access_validation_client::check_approval_evidence in agent_access_worker::access_request_approval_validates_exact_scope
}

}
