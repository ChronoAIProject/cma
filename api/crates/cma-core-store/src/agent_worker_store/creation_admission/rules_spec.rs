verus! {

// An absent flag was never requested. A stored value of another type leaves both flags unknown.
pub open spec fn creation_admission_flag(stored: StoredFlag, reported: Option<bool>) -> bool {
    match stored {
        StoredFlag::Missing => reported == Some(false),
        StoredFlag::Value(value) => reported == Some(value),
        StoredFlag::Malformed => false,
    }
}

pub open spec fn creation_admission_rule(
    owner: &str, stored: &StoredAdmission, result: Option<SelectedAdmission>,
) -> bool {
    let owned = stored.owner matches Some(name) && name@ == owner@;
    match result {
        None => !owned || stored.created_at_ms is None,
        Some(selected) => {
            &&& owned && stored.created_at_ms == Some(selected.admitted_at_ms)
            &&& match stored.request {
                Some(request) if !(request.desktop is Malformed) && !(request.machine_included is Malformed) =>
                    creation_admission_flag(request.desktop, selected.desktop)
                        && creation_admission_flag(request.machine_included, selected.machine_included),
                _ => selected.desktop is None && selected.machine_included is None,
            }
        },
    }
}

}
