use cma_sandbox_domain::store::runtime_activity::{
    activity_agent_member, activity_log_matches, activity_row_identity_valid, activity_rows_match,
    activity_sandbox_row_matches, activity_sequence_matches, valid_activity_row_metadata,
    ActivityRowObservation, RuntimeActivityCounter,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_activity_counter_index(counter: RuntimeActivityCounter) {
    use RuntimeActivityCounter::*;
    let first = Desktop.index();
    let last = LogProjectionThrough.index();
    assert(first == 0 && last == 10); // checks activity_counter_index_rule with runtime_activity_vector_client::check_activity_counter_index in store_cases::activity_vector_requires_complete_row_and_log_stamps
    let result = counter.index();
    assert(result < 11);
    assert(result == 1 <==> counter is CommandAdmission);
    assert(result == 2 <==> counter is ConversationAdmission);
    assert(result == 3 <==> counter is ConversationReopen);
    assert(result == 4 <==> counter is WorkspaceAdmission);
    assert(result == 5 <==> counter is OwnedWorkspaceAdmission);
    assert(result == 6 <==> counter is Maintenance);
    assert(result == 7 <==> counter is WorkNextFence);
    assert(result == 8 <==> counter is CommandLastOrder);
    assert(result == 9 <==> counter is CommandNextFence);
    assert(result == 10 <==> counter is LogProjectionThrough);
}

pub fn check_activity_row_equality(left: &ActivityRowObservation<'_>, right: &ActivityRowObservation<'_>) {
    let missing = ActivityRowObservation {
        id: "a", metadata_sha256: "b", revision: Some(1), last_seq: Some(0),
        active: false, counters: [None; 11],
    };
    let null = ActivityRowObservation {
        id: "a", metadata_sha256: "b", revision: Some(1), last_seq: Some(0),
        active: false, counters: [Some(None), None, None, None, None, None, None, None, None, None, None],
    };
    let same = activity_rows_match(&missing, &missing);
    let changed = activity_rows_match(&missing, &null);
    assert(same && !changed); // checks activity_row_equality_rule with runtime_activity_vector_client::check_activity_row_equality in store_cases::activity_vector_requires_complete_row_and_log_stamps
    let result = activity_rows_match(left, right);
    assert(result ==> left.id@ == right.id@ && left.metadata_sha256@ == right.metadata_sha256@);
    assert(result ==> left.revision == right.revision && left.last_seq == right.last_seq);
    assert(result ==> left.active == right.active);
    assert(result ==> forall|i: int| 0 <= i < 11 ==> #[trigger] left.counters@[i] == right.counters@[i]);
}

pub fn check_activity_sequence() {
    let empty: &[u64] = &[];
    let expected: &[u64] = &[1, 2, 3];
    let changed: &[u64] = &[1, 2, 4];
    let truncated: &[u64] = &[1, 2];
    let equal = |pair: (&u64, &u64)| -> (same: bool)
        ensures same == (*pair.0 == *pair.1)
    { *pair.0 == *pair.1 };
    let same = activity_sequence_matches(empty, empty, equal);
    let drift = activity_sequence_matches(expected, changed, equal);
    let shorter = activity_sequence_matches(expected, truncated, equal);
    assert(empty@.len() == 0 && expected@.len() == 3 && truncated@.len() == 2);
    assert(expected@[2] == 3 && changed@[2] == 4);
    assert(!equal.ensures(((&expected@[2], &changed@[2]),), true));
    assert(same); // checks activity_sequence_equality_rule with runtime_activity_vector_client::check_activity_sequence in store_cases::activity_vector_requires_complete_row_and_log_stamps
    assert(!drift);
    assert(!shorter);
}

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

pub fn check_activity_row_metadata(digest: &str) {
    proof {
        reveal_strlit("row");
        reveal_strlit("f");
        reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaF");
        vstd::string::is_ascii_spec_bytes("row");
        vstd::string::is_ascii_spec_bytes("f");
        vstd::string::is_ascii_spec_bytes("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaF");
    }
    let accepted = valid_activity_row_metadata("row", None, digest);
    let ghost bytes = digest.spec_bytes();
    assert(accepted <==> bytes.len() == 64 && (forall |i: int| 0 <= i < 64 ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102))); // checks activity_row_metadata_rule with runtime_activity_vector_client::check_activity_row_metadata in store_cases::activity_vector_requires_complete_row_and_log_stamps
    let short = valid_activity_row_metadata("row", None, "f");
    let uppercase = valid_activity_row_metadata("row", None, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaF");
    let zero_revision = valid_activity_row_metadata("row", Some(0), digest);
    assert(!short);
    proof {
        let upper = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaF";
        assert(upper.spec_bytes().len() == 64 && upper.spec_bytes()[63] == 70);
        assert(58 <= upper.spec_bytes()[63] < 97);
    }
    assert(!uppercase);
    assert(!zero_revision);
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
