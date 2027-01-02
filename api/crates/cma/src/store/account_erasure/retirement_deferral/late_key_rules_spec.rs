verus! {

pub open spec fn erasure_late_credential_lookup_rule(
    managed: bool, current: bool, pending: bool, revoke_debt: bool, lookup: bool,
) -> bool {
    let occupied = current || pending || revoke_debt;
    lookup <==> (managed && !occupied)
}

pub open spec fn erasure_late_issuance_owner_rule(
    accepted: bool, owner: &str, expected_owner: &str, allowed: bool,
) -> bool {
    allowed <==> (owner@ == expected_owner@ && accepted)
}

pub open spec fn erasure_late_material_key_rule(
    material: LateMaterial, sandbox: &str, owner: &str, generation: i64, key: Option<&str>,
) -> bool {
    let historically_managed = material.source is None || material.source == Some(Ok(true));
    let allowed = historically_managed
        && (material.sandbox matches Some(value) && value@ == sandbox@)
        && (material.owner matches Some(value) && value@ == owner@)
        && material.generation == Some(generation);
    match key {
        None => !allowed || material.key is None,
        Some(key) => allowed && (material.key matches Some(stored) && stored@ == key@),
    }
}

pub open spec fn erasure_late_revocation_rule<T>(
    candidate: T, row: RevocationCustody, sandbox: &str, owner: &str, key: &str,
    allowed: Option<T>,
) -> bool {
    let same_custody = (row.sandbox matches Some(value) && value@ == sandbox@)
        && (row.owner matches Some(value) && value@ == owner@)
        && (row.key matches Some(value) && value@ == key@);
    &&& (allowed is Some) == same_custody
    &&& match allowed {
        Some(value) => value == candidate,
        None => true,
    }
}

}

verus! {

pub open spec fn erasure_late_key_connection_rule(
    pinned: Option<&str>, route: Option<Result<&str, ()>>, choice: LateKeyConnection,
) -> bool {
    let pin = match pinned {
        Some(value) => Some(value@),
        None => None,
    };
    let unavailable = route matches Some(Err(()));
    let conflict = match (pinned, route) {
        (Some(pin), Some(Ok(service))) => pin@ != service@,
        _ => false,
    };
    match choice {
        LateKeyConnection::Refuse => unavailable || conflict,
        LateKeyConnection::Use(chosen) => match route {
            None => match chosen {
                Some(value) => pin == Some(value@),
                None => pin is None,
            },
            Some(Ok(service)) => !conflict
                && (chosen matches Some(value) && value@ == service@),
            Some(Err(())) => false,
        },
    }
}

}
