use cma_sandbox_ops::credential_replay::{
    material_owner, replay_material, MaterialOwner, MaterialOwnerObservations, ReplayAuthority,
    ReplayGrant, ReplayIntent, ReplayObservations,
};
use vstd::prelude::*;

verus! {

pub fn material_owner_checks_identifiers_before_source_material_and_connection() {
    proof {
        reveal_strlit("owner");
        reveal_strlit("foreign owner");
        reveal_strlit("sandbox");
        reveal_strlit("foreign sandbox");
    }
    let owner = MaterialOwner { owner: "owner", sandbox: "sandbox" };
    let foreign_owner = MaterialOwner { owner: "foreign owner", sandbox: "sandbox" };
    let foreign_sandbox = MaterialOwner { owner: "owner", sandbox: "foreign sandbox" };
    let unread = MaterialOwnerObservations { source: None, material: None, connection: None };
    let source = MaterialOwnerObservations { source: Some(true), ..unread };
    let material = MaterialOwnerObservations { material: Some(true), ..source };
    let all = MaterialOwnerObservations { connection: Some(true), ..material };
    let source_mismatch = MaterialOwnerObservations { source: Some(false), ..all };
    let material_mismatch = MaterialOwnerObservations { material: Some(false), ..all };
    let connection_mismatch = MaterialOwnerObservations { connection: Some(false), ..all };
    let wrong_owner = material_owner(&foreign_owner, &owner, all);
    let wrong_sandbox = material_owner(&foreign_sandbox, &owner, all);
    let read_source = material_owner(&owner, &owner, unread);
    let wrong_source = material_owner(&owner, &owner, source_mismatch);
    let read_material = material_owner(&owner, &owner, source);
    let wrong_material = material_owner(&owner, &owner, material_mismatch);
    let read_connection = material_owner(&owner, &owner, material);
    let wrong_connection = material_owner(&owner, &owner, connection_mismatch);
    let exact = material_owner(&owner, &owner, all);
    assert(wrong_owner is Refuse && wrong_sandbox is Refuse && read_source is ReadSource && wrong_source is Refuse && read_material is ReadMaterial && wrong_material is Refuse && read_connection is ReadConnection && wrong_connection is Refuse && exact is Accept); // checks material_owner_result with credential_replay::material_owner_checks_identifiers_before_source_material_and_connection in credential_replay::material_owner_checks_identifiers_before_source_material_and_connection
}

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
