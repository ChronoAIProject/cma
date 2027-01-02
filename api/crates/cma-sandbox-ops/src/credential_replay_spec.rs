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
            Some((source, expected_source)) => {
                if !material_sources_agree(source, expected_source) {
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

pub open spec fn material_sources_agree(left: MaterialSource, right: MaterialSource) -> bool {
    match (left, right) {
        (MaterialSource::Managed, MaterialSource::Managed) => left == right,
        (
            MaterialSource::ManagedConnection { service, connection, repository, public_write },
            MaterialSource::ManagedConnection {
                service: wanted_service,
                connection: wanted_connection,
                repository: wanted_repository,
                public_write: wanted_public_write,
            },
        ) => service@ == wanted_service@ && connection@ == wanted_connection@
            && repository@ == wanted_repository@ && public_write == wanted_public_write,
        (
            MaterialSource::Binding { id, tool_endpoint },
            MaterialSource::Binding { id: wanted_id, tool_endpoint: wanted_endpoint },
        ) => id@ == wanted_id@ && match (tool_endpoint, wanted_endpoint) {
            (Some(actual), Some(expected)) => actual@ == expected@,
            _ => tool_endpoint.is_none() && wanted_endpoint.is_none(),
        },
        (
            MaterialSource::Provided { key_sha256 },
            MaterialSource::Provided { key_sha256: wanted_key_sha256 },
        ) => key_sha256@ == wanted_key_sha256@,
        _ => ((left is Managed) == (right is Managed))
            && ((left is ManagedConnection) == (right is ManagedConnection))
            && ((left is Binding) == (right is Binding))
            && ((left is Provided) == (right is Provided)),
    }
}

pub open spec fn replay_material_result<Operation, Maintenance, ClockError>(
    authority: Option<ReplayAuthority>,
    grant: Option<ReplayGrant<Operation, Maintenance>>,
    intent: ReplayIntent,
    observed: ReplayObservations<ClockError>,
    result: ReplayMaterialAction<Operation>,
) -> bool {
    match (authority, grant) {
        (Some(authority), Some(ReplayGrant::Create(operation) | ReplayGrant::Revive(operation))) => {
            match observed.clock_seconds {
                None => result is ReadClock,
                Some(Err(_)) => result is Uncertain,
                Some(Ok(now)) => {
                    if !(intent.identity is Prepared) {
                        result is Uncertain
                    } else {
                        match observed.originating_fence {
                            None => result matches ReplayMaterialAction::ReadOrigin(requested)
                                && requested == operation,
                            Some(origin) => {
                                let exact = intent.originating_fence == origin && intent.generation == authority.generation
                                    && intent.created_at@ == authority.issued_at@;
                                if !exact {
                                    result is Uncertain
                                } else {
                                    match observed.expiry_seconds {
                                        None => result is ReadExpiry,
                                        Some(None) => result is Uncertain,
                                        Some(Some(expiry)) if expiry <= *now => result is Uncertain,
                                        Some(Some(_)) => match observed.grant_fingerprint {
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
                        }
                    }
                },
            }
        },
        _ => result is ReturnOwned,
    }
}

}
