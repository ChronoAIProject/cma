use cma_sandbox_ops::credential_replay::{
    material_owner, replay_material, IssuanceIdentity, MaterialOwner, MaterialOwnerAction, MaterialOwnerObservations,
    MaterialSource, ReplayAuthority, ReplayGrant, ReplayIntent, ReplayMaterialAction,
    ReplayObservations,
};

#[test]
fn material_owner_checks_identifiers_before_source_material_and_connection() {
    use MaterialOwnerAction::{Accept, ReadConnection, ReadMaterial, ReadSource, Refuse};
    let expected = MaterialOwner {
        owner: "owner",
        sandbox: "sandbox",
    };
    let wrong_sandbox = MaterialOwner {
        owner: "owner",
        sandbox: "foreign",
    };
    let unread = MaterialOwnerObservations::default();
    let source = MaterialOwnerObservations {
        source: Some((MaterialSource::Managed, MaterialSource::Managed)),
        ..unread
    };
    let material = MaterialOwnerObservations {
        material: Some(true),
        ..source
    };
    let all = MaterialOwnerObservations {
        connection: Some(true),
        ..material
    };
    assert_eq!(material_owner(&wrong_sandbox, &expected, all), Refuse);
    assert_eq!(material_owner(&expected, &expected, unread), ReadSource);
    assert_eq!(material_owner(&expected, &expected, source), ReadMaterial);
    assert_eq!(
        material_owner(&expected, &expected, material),
        ReadConnection
    );
    assert_eq!(material_owner(&expected, &expected, all), Accept);
    for observed in [
        MaterialOwnerObservations {
            source: Some((
                MaterialSource::Managed,
                MaterialSource::Provided {
                    key_sha256: "shared",
                },
            )),
            ..all
        },
        MaterialOwnerObservations {
            material: Some(false),
            ..all
        },
        MaterialOwnerObservations {
            connection: Some(false),
            ..all
        },
    ] {
        assert_eq!(material_owner(&expected, &expected, observed), Refuse);
    }
}

#[test]
fn replay_material_reads_only_after_exact_custody_and_issuance() {
    use ReplayMaterialAction::{ReadClock, ReadExpiry, ReadFingerprint, ReturnOwned, Uncertain};

    let authority = Some(ReplayAuthority {
        generation: 5,
        issued_at: "issued",
        grant_fingerprint: "expected",
    });
    let prepared = IssuanceIdentity::Prepared {
        provider_identity: String::new(),
        request_digest: String::new(),
    };
    let intent = ReplayIntent {
        identity: &prepared,
        originating_fence: 7,
        generation: 5,
        created_at: "issued",
    };
    let clock_read: Result<u64, ()> = Ok(11);
    let unread = ReplayObservations {
        clock_seconds: None,
        originating_fence: Some(7),
        expiry_seconds: None,
        grant_fingerprint: None,
    };
    let now = ReplayObservations {
        clock_seconds: Some(&clock_read),
        ..unread
    };
    let expired = ReplayObservations {
        expiry_seconds: Some(Some(11)),
        ..now
    };
    let live = ReplayObservations {
        expiry_seconds: Some(Some(12)),
        ..now
    };
    let read = |grant_fingerprint| ReplayObservations {
        grant_fingerprint: Some(grant_fingerprint),
        ..live
    };
    for (grant, observation, expected) in [
        (None, unread, ReturnOwned),
        (Some(ReplayGrant::Active(())), unread, ReturnOwned),
        (
            Some(ReplayGrant::Revive(7)),
            ReplayObservations {
                originating_fence: None,
                ..now
            },
            ReplayMaterialAction::ReadOrigin(7),
        ),
        (Some(ReplayGrant::<u64, ()>::Create(7)), unread, ReadClock),
        (Some(ReplayGrant::<u64, ()>::Create(7)), now, ReadExpiry),
        (Some(ReplayGrant::<u64, ()>::Create(7)), expired, Uncertain),
        (
            Some(ReplayGrant::<u64, ()>::Revive(7)),
            live,
            ReadFingerprint,
        ),
        (
            Some(ReplayGrant::<u64, ()>::Revive(7)),
            read(Some("other")),
            Uncertain,
        ),
        (
            Some(ReplayGrant::<u64, ()>::Revive(7)),
            read(None),
            Uncertain,
        ),
        (
            Some(ReplayGrant::<u64, ()>::Revive(7)),
            read(Some("expected")),
            ReturnOwned,
        ),
        (
            Some(ReplayGrant::<u64, ()>::Revive(8)),
            ReplayObservations {
                originating_fence: Some(8),
                ..live
            },
            Uncertain,
        ),
    ] {
        assert_eq!(
            replay_material(authority, grant, intent, observation),
            expected
        );
    }
    assert_eq!(
        replay_material(
            None,
            Some(ReplayGrant::<u64, ()>::Create(7)),
            intent,
            unread
        ),
        ReturnOwned
    );
}
