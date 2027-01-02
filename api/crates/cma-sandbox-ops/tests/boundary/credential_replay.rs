use cma_sandbox_ops::credential_replay::{
    ReplayAuthority, ReplayGrant, ReplayIntent, ReplayMaterialAction, ReplayObservations,
    replay_material,
};

#[test]
fn replay_material_reads_only_after_exact_custody_and_issuance() {
    use ReplayMaterialAction::{ReadClock, ReadExpiry, ReadFingerprint, ReturnOwned, Uncertain};

    let authority = Some(ReplayAuthority {
        generation: 5,
        issued_at: "issued",
        grant_fingerprint: "expected",
    });
    let intent = ReplayIntent {
        prepared: true,
        originating_fence: 7,
        generation: 5,
        created_at: "issued",
    };
    let unread = ReplayObservations {
        clock_seconds: None,
        expiry_seconds: None,
        grant_fingerprint: None,
    };
    let now = ReplayObservations {
        clock_seconds: Some(Some(11)),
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
        (ReplayGrant::Existing, unread, ReturnOwned),
        (ReplayGrant::Create(7), unread, ReadClock),
        (ReplayGrant::Create(7), now, ReadExpiry),
        (ReplayGrant::Create(7), expired, Uncertain),
        (ReplayGrant::Revive(7), live, ReadFingerprint),
        (ReplayGrant::Revive(7), read(Some("other")), Uncertain),
        (ReplayGrant::Revive(7), read(None), Uncertain),
        (ReplayGrant::Revive(7), read(Some("expected")), ReturnOwned),
        (ReplayGrant::Revive(8), live, Uncertain),
    ] {
        assert_eq!(
            replay_material(authority, grant, intent, observation),
            expected
        );
    }
    assert_eq!(
        replay_material(None, ReplayGrant::Create(7), intent, unread),
        ReturnOwned
    );
}
