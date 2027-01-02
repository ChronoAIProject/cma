use cma_core_store::agent_worker_store::creation_admission::rules::{
    select_admission, SelectedAdmission, StoredAdmission, StoredFlag, StoredRequest,
};

#[test]
fn typed_flags_reach_only_their_owner() {
    let stored = |desktop, machine_included| StoredAdmission {
        owner: Some("owner"),
        created_at_ms: Some(1_234),
        request: Some(StoredRequest {
            desktop,
            machine_included,
        }),
    };
    let selected = |desktop, machine_included| {
        Some(SelectedAdmission {
            admitted_at_ms: 1_234,
            desktop,
            machine_included,
        })
    };
    let typed = stored(StoredFlag::Value(true), StoredFlag::Missing);
    assert_eq!(
        select_admission("owner", &typed),
        selected(Some(true), Some(false))
    );
    for malformed in [
        stored(StoredFlag::Malformed, StoredFlag::Value(true)),
        stored(StoredFlag::Value(true), StoredFlag::Malformed),
    ] {
        assert_eq!(select_admission("owner", &malformed), selected(None, None));
    }
    assert_eq!(select_admission("another", &typed), None);
    for refused in [
        StoredAdmission {
            owner: None,
            ..typed
        },
        StoredAdmission {
            created_at_ms: None,
            ..typed
        },
    ] {
        assert_eq!(select_admission("owner", &refused), None);
    }
}
