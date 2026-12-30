use cma_sandbox_domain::store::runtime_activity::{
    activity_agent_member, activity_log_matches, activity_row_identity_valid, activity_sandbox_row_matches,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_activity_row(id: &str, revision: Option<u64>) {
    proof {
        reveal_strlit(" ");
        reveal_strlit("");
        vstd::string::is_ascii_spec_bytes(" ");
        vstd::string::is_ascii_spec_bytes("");
    }
    let legacy = activity_row_identity_valid(" ", None);
    let missing = activity_row_identity_valid("", Some(1));
    assert(legacy && !missing); // checks activity_row_rule with runtime_activity_vector_client::check_activity_row in store_cases::activity_vector_requires_complete_row_and_log_stamps
    let zero = activity_row_identity_valid(" ", Some(0));
    assert(!zero);
    let result = activity_row_identity_valid(id, revision);
    assert(result ==> 0 < id.spec_bytes().len() <= 512 && revision != Some(0));
    assert(result ==> forall|i: int| 0 <= i < id@.len() ==> {
        let code = (#[trigger] id@[i]) as u32;
        !(code < 32 || 127 <= code <= 159)
    });
}

pub fn check_activity_sandbox_row(
    sandbox: &str, recorded: &str, revision: Option<u64>, sequence: Option<u64>,
) {
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let present = activity_sandbox_row_matches("one", "one", Some(1), Some(0));
    let wrong = activity_sandbox_row_matches("one", "two", Some(1), Some(0));
    assert(present && !wrong); // checks activity_sandbox_row_rule with runtime_activity_vector_client::check_activity_sandbox_row in store_cases::activity_vector_requires_complete_row_and_log_stamps
    let missing = activity_sandbox_row_matches("one", "one", Some(1), None);
    assert(!missing);
    let result = activity_sandbox_row_matches(sandbox, recorded, revision, sequence);
    assert(result <==> sandbox@ == recorded@ && revision is Some && sequence is Some);
}

pub fn check_activity_agent_member(agents: &[&str], id: &str) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let last = activity_agent_member(&["a", "b"], "b");
    let foreign = activity_agent_member(&["a"], "b");
    assert(last && !foreign); // checks activity_agent_member_rule with runtime_activity_vector_client::check_activity_agent_member in store_cases::activity_vector_requires_complete_row_and_log_stamps
    let empty = activity_agent_member(&[], "a");
    assert(!empty);
    let result = activity_agent_member(agents, id);
    assert(!result <==> forall|i: int| 0 <= i < agents@.len() ==> (#[trigger] agents@[i])@ != id@);
}

pub fn check_activity_log(
    revision: Option<u64>, sequence: Option<u64>, rows: usize, first: Option<Option<u64>>,
) {
    let absent = activity_log_matches(Some(1), Some(0), 0, None);
    let incomplete = activity_log_matches(Some(1), Some(1), 0, None);
    assert(absent && !incomplete); // checks activity_log_rule with runtime_activity_vector_client::check_activity_log in store_cases::activity_vector_requires_complete_row_and_log_stamps
    let exact = activity_log_matches(Some(1), Some(1), 1, Some(Some(1)));
    let duplicate = activity_log_matches(Some(1), Some(1), 2, Some(Some(1)));
    let unsequenced = activity_log_matches(Some(1), Some(0), 1, Some(None));
    assert(exact && !duplicate && !unsequenced);
    let result = activity_log_matches(revision, sequence, rows, first);
    assert(result ==> revision is Some && sequence is Some);
    assert(result ==> rows <= 1);
    assert(result && rows == 1 ==> first == Some(sequence));
    assert(result && rows == 0 ==> sequence == Some(0) && first is None);
}

}
