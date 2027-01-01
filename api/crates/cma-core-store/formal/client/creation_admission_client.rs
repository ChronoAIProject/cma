use cma_core_store::agent_worker_store::creation_admission::rules::*;
use vstd::prelude::*;

verus! {

fn only_the_owner_reads_typed_flags() {
    let request = StoredRequest { desktop: StoredFlag::Value(true), machine_included: StoredFlag::Missing };
    let stored = StoredAdmission { owner: Some("owner"), created_at_ms: Some(1234), request: Some(request) };
    let exact = select_admission("owner", &stored);
    let mixed = select_admission("owner", &StoredAdmission {
        request: Some(StoredRequest { machine_included: StoredFlag::Malformed, ..request }), ..stored });
    let bare = select_admission("owner", &StoredAdmission { request: None, ..stored });
    let foreign = select_admission("another", &stored);
    let undated = select_admission("owner", &StoredAdmission { created_at_ms: None, ..stored });
    proof { reveal_strlit("owner"); reveal_strlit("another"); assert("owner"@.len() != "another"@.len()); }
    assert(exact == Some(SelectedAdmission { admitted_at_ms: 1234, desktop: Some(true), machine_included: Some(false) }) && mixed == Some(SelectedAdmission { admitted_at_ms: 1234, desktop: None, machine_included: None }) && bare == mixed && foreign is None && undated is None); // checks creation_admission_rule with creation_admission_client::only_the_owner_reads_typed_flags in creation_admission::typed_flags_reach_only_their_owner
}

}
