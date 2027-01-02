use cma_sandbox_ops::credential_replay::{
    replay_material, ReplayAuthority, ReplayGrant, ReplayIntent, ReplayObservations,
};
use vstd::prelude::*;

verus! {

pub fn replay_material_reads_only_after_exact_custody_and_issuance() {
    proof {
        reveal_strlit("issued");
        reveal_strlit("other time");
        reveal_strlit("grant");
        reveal_strlit("other grant");
    }
    let authority = Some(ReplayAuthority {
        generation: 5,
        issued_at: "issued",
        grant_fingerprint: "grant",
    });
    let exact = ReplayIntent {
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
    let bad_clock = ReplayObservations { clock_seconds: Some(None), ..unread };
    let clock = ReplayObservations { clock_seconds: Some(Some(11)), ..unread };
    let bad_expiry = ReplayObservations { expiry_seconds: Some(None), ..clock };
    let expired = ReplayObservations { expiry_seconds: Some(Some(11)), ..clock };
    let live = ReplayObservations { expiry_seconds: Some(Some(12)), ..clock };
    let bad_fingerprint = ReplayObservations { grant_fingerprint: Some(None), ..live };
    let foreign_fingerprint = ReplayObservations { grant_fingerprint: Some(Some("other grant")), ..live };
    let fingerprint = ReplayObservations { grant_fingerprint: Some(Some("grant")), ..live };
    let create = ReplayGrant::Create(7);
    let revive = ReplayGrant::Revive(7);

    let refused_ownership = replay_material(None, create, exact, bad_clock);
    let bypass = replay_material(authority, ReplayGrant::Existing, exact, bad_clock);
    let read_clock = replay_material(authority, create, ReplayIntent { prepared: false, ..exact }, unread);
    let invalid_clock = replay_material(authority, create, exact, bad_clock);
    let wrong_origin = replay_material(authority, ReplayGrant::Revive(8), exact, clock);
    let wrong_identity = replay_material(authority, revive, ReplayIntent { prepared: false, ..exact }, clock);
    let wrong_generation = replay_material(authority, revive, ReplayIntent { generation: 6, ..exact }, clock);
    let wrong_timestamp = replay_material(authority, revive, ReplayIntent { created_at: "other time", ..exact }, clock);
    let read_expiry = replay_material(authority, revive, exact, clock);
    let invalid_expiry = replay_material(authority, revive, exact, bad_expiry);
    let expiry_at_equality = replay_material(authority, create, exact, expired);
    let read_fingerprint = replay_material(authority, revive, exact, live);
    let invalid_fingerprint = replay_material(authority, revive, exact, bad_fingerprint);
    let mismatched_fingerprint = replay_material(authority, revive, exact, foreign_fingerprint);
    let accepted = replay_material(authority, revive, exact, fingerprint);
    assert(refused_ownership is ReturnOwned && bypass is ReturnOwned && read_clock is ReadClock && invalid_clock is Uncertain && wrong_origin is Uncertain && wrong_identity is Uncertain && wrong_generation is Uncertain && wrong_timestamp is Uncertain && read_expiry is ReadExpiry && invalid_expiry is Uncertain && expiry_at_equality is Uncertain && read_fingerprint is ReadFingerprint && invalid_fingerprint is Uncertain && mismatched_fingerprint is Uncertain && accepted is ReturnOwned); // checks replay_material_result with credential_replay::replay_material_reads_only_after_exact_custody_and_issuance in credential_replay::replay_material_reads_only_after_exact_custody_and_issuance
}

}
