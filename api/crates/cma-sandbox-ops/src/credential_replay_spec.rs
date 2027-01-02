verus! {

pub open spec fn material_owner_result(
    actual: &MaterialOwner,
    expected: &MaterialOwner,
    observed: MaterialOwnerObservations,
    result: MaterialOwnerAction,
) -> bool {
    let exact = actual.owner@ == expected.owner@ && actual.sandbox@ == expected.sandbox@;
    if !exact {
        result is Refuse
    } else {
        match observed.source {
            None => result is ReadSource,
            Some(source) => {
                if !source {
                    result is Refuse
                } else {
                    match observed.material {
                        None => result is ReadMaterial,
                        Some(material) => {
                            if !material {
                                result is Refuse
                            } else {
                                match observed.connection {
                                    None => result is ReadConnection,
                                    Some(connection) => {
                                        (result is Accept <==> connection)
                                            && (result is Refuse <==> !connection)
                                    },
                                }
                            }
                        },
                    }
                }
            },
        }
    }
}

pub open spec fn replay_material_result(
    authority: Option<ReplayAuthority>,
    grant: ReplayGrant,
    intent: ReplayIntent,
    observations: ReplayObservations,
    result: ReplayMaterialAction,
) -> bool {
    match (authority, grant) {
        (Some(authority), ReplayGrant::Create(origin) | ReplayGrant::Revive(origin)) => match observations.clock_seconds {
            None => result is ReadClock,
            Some(None) => result is Uncertain,
            Some(Some(now)) => {
                let exact_issuance = intent.prepared && intent.originating_fence == origin
                    && intent.generation == authority.generation && intent.created_at@ == authority.issued_at@;
                if !exact_issuance {
                    result is Uncertain
                } else {
                    match observations.expiry_seconds {
                        None => result is ReadExpiry,
                        Some(None) => result is Uncertain,
                        Some(Some(expiry)) if expiry <= now => result is Uncertain,
                        Some(Some(_)) => match observations.grant_fingerprint {
                            None => result is ReadFingerprint,
                            Some(None) => result is Uncertain,
                            Some(Some(fingerprint)) => {
                                (result is ReturnOwned <==> fingerprint@ == authority.grant_fingerprint@)
                                    && (result is Uncertain <==> fingerprint@ != authority.grant_fingerprint@)
                            },
                        },
                    }
                }
            },
        },
        _ => result is ReturnOwned,
    }
}

}
