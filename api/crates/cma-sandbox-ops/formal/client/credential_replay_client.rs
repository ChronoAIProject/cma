use cma_sandbox_ops::credential_replay::{
    IssuanceIdentity, material_owner, replay_material, MaterialOwner, MaterialOwnerObservations, MaterialSource, ReplayAuthority,
    ReplayGrant, ReplayIntent, ReplayMaterialAction, ReplayObservations,
};
use vstd::prelude::*;

verus! {

pub fn material_owner_checks_identifiers_before_source_material_and_connection() {
    proof {
        reveal_strlit("owner");
        reveal_strlit("foreign owner");
        reveal_strlit("sandbox");
        reveal_strlit("foreign sandbox");
        reveal_strlit("service");
        reveal_strlit("connection");
        reveal_strlit("repository");
        reveal_strlit("different repository");
        reveal_strlit("binding");
        reveal_strlit("https://example.invalid");
    }
    let owner = MaterialOwner { owner: "owner", sandbox: "sandbox" };
    let foreign_owner = MaterialOwner { owner: "foreign owner", sandbox: "sandbox" };
    let foreign_sandbox = MaterialOwner { owner: "owner", sandbox: "foreign sandbox" };
    let unread = MaterialOwnerObservations { source: None, material: None, connection: None };
    let source = MaterialOwnerObservations { source: Some((MaterialSource::Managed, MaterialSource::Managed)), ..unread };
    let material = MaterialOwnerObservations { material: Some(true), ..source };
    let all = MaterialOwnerObservations { connection: Some(true), ..material };
    let source_mismatch = MaterialOwnerObservations { source: Some((MaterialSource::Managed, MaterialSource::Provided { key_sha256: "shared" })), ..all };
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
    let connection_source = MaterialSource::ManagedConnection {
        service: "service", connection: "connection", repository: "repository", public_write: false,
    };
    let other_repository = MaterialSource::ManagedConnection {
        service: "service", connection: "connection", repository: "different repository", public_write: false,
    };
    let other_access = MaterialSource::ManagedConnection {
        service: "service", connection: "connection", repository: "repository", public_write: true,
    };
    let binding = MaterialSource::Binding { id: "binding", tool_endpoint: Some("https://example.invalid") };
    let binding_without_endpoint = MaterialSource::Binding { id: "binding", tool_endpoint: None };
    let exact_connection = material_owner(&owner, &owner, MaterialOwnerObservations {
        source: Some((connection_source, connection_source)), ..all
    });
    let wrong_repository = material_owner(&owner, &owner, MaterialOwnerObservations {
        source: Some((connection_source, other_repository)), ..all
    });
    let wrong_access = material_owner(&owner, &owner, MaterialOwnerObservations {
        source: Some((connection_source, other_access)), ..all
    });
    let wrong_endpoint = material_owner(&owner, &owner, MaterialOwnerObservations {
        source: Some((binding, binding_without_endpoint)), ..all
    });
    assert(wrong_owner is Refuse && wrong_sandbox is Refuse && read_source is ReadSource && wrong_source is Refuse && read_material is ReadMaterial && wrong_material is Refuse && read_connection is ReadConnection && wrong_connection is Refuse && exact is Accept && exact_connection is Accept && wrong_repository is Refuse && wrong_access is Refuse && wrong_endpoint is Refuse); // checks material_owner_result with credential_replay::material_owner_checks_identifiers_before_source_material_and_connection in credential_replay::material_owner_checks_identifiers_before_source_material_and_connection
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
    let prepared = IssuanceIdentity::Prepared { provider_identity: String::new(), request_digest: String::new() };
    let exact = ReplayIntent {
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
    let failed_read: Result<u64, ()> = Err(());
    let bad_clock = ReplayObservations { clock_seconds: Some(&failed_read), ..unread };
    let clock = ReplayObservations { clock_seconds: Some(&clock_read), ..unread };
    let bad_expiry = ReplayObservations { expiry_seconds: Some(None), ..clock };
    let expired = ReplayObservations { expiry_seconds: Some(Some(11)), ..clock };
    let live = ReplayObservations { expiry_seconds: Some(Some(12)), ..clock };
    let bad_fingerprint = ReplayObservations { grant_fingerprint: Some(None), ..live };
    let foreign_fingerprint = ReplayObservations { grant_fingerprint: Some(Some("other grant")), ..live };
    let fingerprint = ReplayObservations { grant_fingerprint: Some(Some("grant")), ..live };
    let create = Some(ReplayGrant::<u64, ()>::Create(7));
    let revive = Some(ReplayGrant::<u64, ()>::Revive(7));

    let refused_ownership = replay_material(None, create, exact, bad_clock);
    let bypass = replay_material(authority, None::<ReplayGrant<u64, ()>>, exact, bad_clock);
    let maintenance = replay_material(authority, Some(ReplayGrant::<u64, ()>::Active(())), exact, bad_clock);
    let read_origin = replay_material(authority, revive, exact, ReplayObservations { originating_fence: None, ..clock });
    let read_clock = replay_material(authority, create, ReplayIntent { identity: &IssuanceIdentity::LegacyUnobserved, ..exact }, unread);
    let invalid_clock = replay_material(authority, create, exact, bad_clock);
    let wrong_origin = replay_material(authority, revive, exact, ReplayObservations { originating_fence: Some(8), ..clock });
    let wrong_identity = replay_material(authority, revive, ReplayIntent { identity: &IssuanceIdentity::LegacyUnobserved, ..exact }, clock);
    let wrong_generation = replay_material(authority, revive, ReplayIntent { generation: 6, ..exact }, clock);
    let wrong_timestamp = replay_material(authority, revive, ReplayIntent { created_at: "other time", ..exact }, clock);
    let read_expiry = replay_material(authority, revive, exact, clock);
    let invalid_expiry = replay_material(authority, revive, exact, bad_expiry);
    let expiry_at_equality = replay_material(authority, create, exact, expired);
    let read_fingerprint = replay_material(authority, revive, exact, live);
    let invalid_fingerprint = replay_material(authority, revive, exact, bad_fingerprint);
    let mismatched_fingerprint = replay_material(authority, revive, exact, foreign_fingerprint);
    let accepted = replay_material(authority, revive, exact, fingerprint);
    assert(refused_ownership is ReturnOwned && bypass is ReturnOwned && maintenance is ReturnOwned && (read_origin matches ReplayMaterialAction::ReadOrigin(7)) && read_clock is ReadClock && invalid_clock is Uncertain && wrong_origin is Uncertain && wrong_identity is Uncertain && wrong_generation is Uncertain && wrong_timestamp is Uncertain && read_expiry is ReadExpiry && invalid_expiry is Uncertain && expiry_at_equality is Uncertain && read_fingerprint is ReadFingerprint && invalid_fingerprint is Uncertain && mismatched_fingerprint is Uncertain && accepted is ReturnOwned); // checks replay_material_result with credential_replay::replay_material_reads_only_after_exact_custody_and_issuance in credential_replay::replay_material_reads_only_after_exact_custody_and_issuance
}

}
