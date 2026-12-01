use super::eligibility_tests::{quarantined_retirement_fixture, upgraded};
use super::quarantine_scope::quarantined_blocks_target;
use super::*;
use layer2_core::sandbox::{
    RuntimeBinding, SandboxHomeRecovery, SandboxRecoveryPause, SandboxRuntimeUpdateRequest,
    SandboxRuntimeUpdateState, TypedFailure,
};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::bson::{deserialize_from_bson, serialize_to_bson, Bson};

fn record_mut(doc: &mut Document) -> &mut Document {
    doc.get_document_mut("record").unwrap()
}

fn lifecycle_mut(doc: &mut Document) -> &mut Document {
    record_mut(doc).get_document_mut("lifecycle").unwrap()
}

fn home_mut(doc: &mut Document) -> &mut Document {
    lifecycle_mut(doc).get_document_mut("home").unwrap()
}

fn native_pool_mut(doc: &mut Document) -> &mut Document {
    home_mut(doc).get_document_mut("native_pool").unwrap()
}

fn disjoint_target(old: &PoolTarget, machine: bool, digest_char: char) -> PoolTarget {
    let mut other = old.clone();
    other.id = if machine {
        format!("machine-{digest_char}")
    } else {
        format!("standard-{digest_char}")
    };
    other.machine = machine;
    other.document_schema_version = if machine { 2 } else { 1 };
    let digest = digest_char.to_string().repeat(64);
    other.plan.config_sha256 = digest.clone();
    other.plan.spec.image =
        crate::warm_pools::deployment_image(format!("registry.example/runtime@sha256:{digest}"));
    if let Some(binding) = other.binding.as_mut() {
        binding.spec = other.plan.spec.clone();
        binding.config_sha256 = digest;
        binding.uid = format!("uid-{digest_char}");
        binding.name = format!("pool-{digest_char}");
        binding.template_name = format!("template-{digest_char}");
        binding.template_uid = format!("template-uid-{digest_char}");
    }
    other
}

fn paused_cold_canary_fixture(with_home_recovery: bool) -> (Document, PoolTarget) {
    let (mut sandbox, mut canary_target, _) = upgraded();
    let canary_image = format!("registry.example/canary@sha256:{}", "e".repeat(64));
    canary_target.plan.spec.cold_canary = true;
    canary_target.plan.spec.image = crate::warm_pools::deployment_image(canary_image.clone());
    canary_target.plan.config_sha256 = "e".repeat(64);
    {
        let binding = canary_target.binding.as_mut().unwrap();
        binding.spec = canary_target.plan.spec.clone();
        binding.config_sha256 = canary_target.plan.config_sha256.clone();
        binding.uid = "canary-pool-uid".into();
        binding.name = "canary-pool".into();
        binding.template_name = "canary-template".into();
        binding.template_uid = "canary-template-uid".into();
    }
    let home = sandbox.lifecycle.home.as_mut().unwrap();
    let native = home.native_pool.as_mut().unwrap();
    native.request.pool = canary_target.binding.clone().unwrap();
    native.claim.as_mut().unwrap().request = native.request.clone();
    home.receipt
        .as_mut()
        .unwrap()
        .native_authority
        .as_mut()
        .unwrap()
        .claim = native.claim.clone().unwrap();
    let attachment = home.attachment().unwrap();
    sandbox.profile.content.runtime_image = Some(canary_image.clone());
    sandbox.profile.digest =
        layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
    sandbox.status = SandboxStatus::Paused;
    let mut suspended = sandbox.runtime.take().unwrap();
    suspended.runtime_version = canary_image;
    sandbox.lifecycle.suspended_runtime = Some(Box::new(suspended));
    sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: attachment.identity().unwrap(),
        source_generation: 1,
        resume_pause: None,
    }));
    sandbox.validate().unwrap();
    let mut doc = crate::store::sandboxes::sandbox_document(&sandbox, 0).unwrap();
    if !with_home_recovery {
        lifecycle_mut(&mut doc).remove("home_recovery");
    }
    doc.insert(
        crate::store::sandbox_quarantine::FIELD,
        doc! {"reason": "invalid_retained_sandbox", "detected_at": layer2_core::now_rfc3339()},
    );
    (doc, canary_target)
}

#[test]
fn quarantined_retirement_fixture_holds_owned_pool_and_unblocks_disjoint_targets() {
    let (marked, _, old, current_image, _) = quarantined_retirement_fixture();
    assert!(quarantined_blocks_target(&marked, &old));

    let mut running_image_target = disjoint_target(&old, false, 'c');
    running_image_target.plan.spec.image = crate::warm_pools::deployment_image(current_image);
    assert!(quarantined_blocks_target(&marked, &running_image_target));

    let unrelated_standard = disjoint_target(&old, false, 'c');
    let unrelated_machine = disjoint_target(&old, true, 'd');
    let mut unbound_disjoint = disjoint_target(&old, false, 'f');
    unbound_disjoint.binding = None;

    assert!(!quarantined_blocks_target(&marked, &unrelated_standard));
    assert!(!quarantined_blocks_target(&marked, &unrelated_machine));
    assert!(!quarantined_blocks_target(&marked, &unbound_disjoint));
}

#[test]
fn paused_cold_canary_holds_matching_pool_or_identities_and_unblocks_disjoint_pools() {
    for with_home_recovery in [true, false] {
        let (paused, canary_target) = paused_cold_canary_fixture(with_home_recovery);
        let unrelated_standard = disjoint_target(&canary_target, false, 'c');
        let unrelated_machine = disjoint_target(&canary_target, true, 'd');

        assert!(quarantined_blocks_target(&paused, &canary_target));
        assert!(!quarantined_blocks_target(&paused, &unrelated_standard));
        assert!(!quarantined_blocks_target(&paused, &unrelated_machine));

        let mut same_image = unrelated_standard.clone();
        same_image.plan.spec.image = canary_target.plan.spec.image.clone();
        assert!(quarantined_blocks_target(&paused, &same_image));

        let mut same_config = unrelated_standard.clone();
        same_config.plan.config_sha256 = canary_target.plan.config_sha256.clone();
        assert!(quarantined_blocks_target(&paused, &same_config));

        let canary_binding = canary_target.binding.as_ref().unwrap();
        let mut same_uid = unrelated_standard.clone();
        same_uid.binding.as_mut().unwrap().uid = canary_binding.uid.clone();
        assert!(quarantined_blocks_target(&paused, &same_uid));

        let mut same_name = unrelated_standard.clone();
        same_name.binding.as_mut().unwrap().name = canary_binding.name.clone();
        assert!(quarantined_blocks_target(&paused, &same_name));

        let mut same_template = unrelated_standard.clone();
        same_template.binding.as_mut().unwrap().template_name =
            canary_binding.template_name.clone();
        assert!(quarantined_blocks_target(&paused, &same_template));

        let mut same_template_uid = unrelated_standard.clone();
        same_template_uid.binding.as_mut().unwrap().template_uid =
            canary_binding.template_uid.clone();
        assert!(quarantined_blocks_target(&paused, &same_template_uid));

        // Paused with suspended_runtime: null still holds its own pool and unblocks disjoint pools.
        let mut no_suspended = paused.clone();
        lifecycle_mut(&mut no_suspended).insert("suspended_runtime", Bson::Null);
        assert!(!quarantined_blocks_target(
            &no_suspended,
            &unrelated_standard
        ));
        assert!(quarantined_blocks_target(&no_suspended, &canary_target));

        // Suspended runtime matching a different target image blocks that target.
        let mut suspended_match = paused.clone();
        lifecycle_mut(&mut suspended_match)
            .get_document_mut("suspended_runtime")
            .unwrap()
            .insert(
                "runtime_version",
                unrelated_standard.plan.spec.image.uri.as_str(),
            );
        assert!(quarantined_blocks_target(
            &suspended_match,
            &unrelated_standard
        ));
    }
}

#[test]
fn malformed_envelope_in_flight_status_and_identity_mismatches_fail_closed() {
    let (marked, _, old, _, _) = quarantined_retirement_fixture();
    let other = disjoint_target(&old, false, 'c');
    assert!(!quarantined_blocks_target(&marked, &other));

    assert!(quarantined_blocks_target(&doc! {}, &other));
    assert!(quarantined_blocks_target(&doc! {"record": "bad"}, &other));

    let mut bad_lifecycle = marked.clone();
    record_mut(&mut bad_lifecycle).insert("lifecycle", "bad");
    assert!(quarantined_blocks_target(&bad_lifecycle, &other));

    let mut bad_profile = marked.clone();
    record_mut(&mut bad_profile).remove("profile");
    assert!(quarantined_blocks_target(&bad_profile, &other));

    for status in [
        SandboxStatus::Provisioning.name(),
        SandboxStatus::Pausing.name(),
        SandboxStatus::Reviving.name(),
        SandboxStatus::Rotating.name(),
        // Quarantined raw rows with retired statuses must still block.
        "installing",
        "credential_rotating",
        "unknown_status",
    ] {
        let mut row = marked.clone();
        row.insert("status", status);
        record_mut(&mut row).insert("status", status);
        assert!(quarantined_blocks_target(&row, &other), "status {status}");
    }

    let mut status_mismatch = marked.clone();
    status_mismatch.insert("status", "paused");
    assert!(quarantined_blocks_target(&status_mismatch, &other));

    let mut owner_mismatch = marked.clone();
    owner_mismatch.insert("owner", "different-owner");
    assert!(quarantined_blocks_target(&owner_mismatch, &other));

    let mut empty_owner = marked.clone();
    empty_owner.insert("owner", "   ");
    record_mut(&mut empty_owner).insert("owner", "   ");
    assert!(quarantined_blocks_target(&empty_owner, &other));

    let mut id_mismatch = marked;
    id_mismatch.insert("_id", "other-sandbox-id");
    assert!(quarantined_blocks_target(&id_mismatch, &other));
}

#[test]
fn unresolved_lifecycle_fields_and_invalid_home_recovery_fail_closed() {
    let (marked, _, old, _, _) = quarantined_retirement_fixture();
    let other = disjoint_target(&old, false, 'c');

    for field in [
        "operation",
        "runtime_provision",
        "failed_provision",
        "unpublished_recovery",
        "home_recovery",
        "checkpoint_capture",
        "background_checkpoint",
        "home_restore",
    ] {
        let mut row = marked.clone();
        lifecycle_mut(&mut row).insert(field, doc! {"marker": true});
        assert!(quarantined_blocks_target(&row, &other), "field {field}");
    }

    let mut attempted = marked.clone();
    lifecycle_mut(&mut attempted).insert("unpublished_recovery_attempted", true);
    assert!(quarantined_blocks_target(&attempted, &other));

    let mut superseded = marked;
    lifecycle_mut(&mut superseded).insert("superseded_homes", vec![doc! {"restore_id": "r1"}]);
    assert!(quarantined_blocks_target(&superseded, &other));

    let (paused, canary_target) = paused_cold_canary_fixture(true);
    let disjoint = disjoint_target(&canary_target, false, 'c');
    assert!(!quarantined_blocks_target(&paused, &disjoint));

    let mut recovery: SandboxHomeRecovery = deserialize_from_bson(
        paused
            .get_document("record")
            .unwrap()
            .get_document("lifecycle")
            .unwrap()
            .get("home_recovery")
            .unwrap()
            .clone(),
    )
    .unwrap();

    let mut with_resume_pause = paused.clone();
    recovery.resume_pause = Some(SandboxRecoveryPause { notice: None });
    lifecycle_mut(&mut with_resume_pause)
        .insert("home_recovery", serialize_to_bson(&recovery).unwrap());
    assert!(quarantined_blocks_target(&with_resume_pause, &disjoint));

    let mut wrong_identity = paused.clone();
    recovery.resume_pause = None;
    recovery.home_identity = "tampered-identity".into();
    lifecycle_mut(&mut wrong_identity)
        .insert("home_recovery", serialize_to_bson(&recovery).unwrap());
    assert!(quarantined_blocks_target(&wrong_identity, &disjoint));

    let mut malformed_recovery = paused;
    lifecycle_mut(&mut malformed_recovery).insert("home_recovery", "not-a-doc");
    assert!(quarantined_blocks_target(&malformed_recovery, &disjoint));
}

#[test]
fn runtime_bindings_updates_profile_and_home_edge_cases_fail_closed() {
    let (marked, _, old, _, _) = quarantined_retirement_fixture();
    let other = disjoint_target(&old, false, 'c');

    let mut done_state = SandboxRuntimeUpdateState {
        checked_at: "2026-11-29T00:00:00Z".into(),
        observed_version: other.plan.spec.image.uri.clone(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: other.plan.spec.image.uri.clone(),
            requested_at: "2026-11-29T00:00:00Z".into(),
            automatic: false,
            started_at: None,
            completed_at: None,
            failure: None,
            retained_transition: None,
        }),
    };
    let disjoint_d = disjoint_target(&old, false, 'd');
    let mut row = marked.clone();
    lifecycle_mut(&mut row).insert("runtime_update", serialize_to_bson(&done_state).unwrap());
    assert!(quarantined_blocks_target(&row, &other));
    assert!(quarantined_blocks_target(&row, &disjoint_d));

    // Completed without started_at is invalid and must keep the global hold.
    done_state.request.as_mut().unwrap().completed_at = Some("2026-11-29T00:05:00Z".into());
    lifecycle_mut(&mut row).insert("runtime_update", serialize_to_bson(&done_state).unwrap());
    assert!(quarantined_blocks_target(&row, &disjoint_d));

    // Completed with failure recorded is invalid and must keep the global hold.
    done_state.request.as_mut().unwrap().started_at = Some("2026-11-29T00:01:00Z".into());
    done_state.request.as_mut().unwrap().failure = Some(TypedFailure {
        class: "update_failed".into(),
        detail: "boom".into(),
    });
    lifecycle_mut(&mut row).insert("runtime_update", serialize_to_bson(&done_state).unwrap());
    assert!(quarantined_blocks_target(&row, &disjoint_d));

    // Valid completed update (started_at + completed_at, no failure) unblocks disjoint targets.
    done_state.request.as_mut().unwrap().failure = None;
    lifecycle_mut(&mut row).insert("runtime_update", serialize_to_bson(&done_state).unwrap());
    assert!(quarantined_blocks_target(&row, &old));
    assert!(!quarantined_blocks_target(&row, &disjoint_d));

    // Invalid RFC3339 completed_at keeps the global hold.
    done_state.request.as_mut().unwrap().completed_at = Some("not-a-timestamp".into());
    lifecycle_mut(&mut row).insert("runtime_update", serialize_to_bson(&done_state).unwrap());
    assert!(quarantined_blocks_target(&row, &disjoint_d));

    let mut corrupt_update = marked.clone();
    lifecycle_mut(&mut corrupt_update).insert("runtime_update", doc! {"unexpected": true});
    assert!(quarantined_blocks_target(&corrupt_update, &other));

    let mut corrupt_runtime = marked.clone();
    record_mut(&mut corrupt_runtime).insert("runtime", doc! {"bad": true});
    assert!(quarantined_blocks_target(&corrupt_runtime, &other));

    let mut top_rv_mismatch = marked.clone();
    top_rv_mismatch.insert("runtime_version", other.plan.spec.image.uri.as_str());
    assert!(quarantined_blocks_target(&top_rv_mismatch, &other));

    let mut profile_match = marked.clone();
    record_mut(&mut profile_match)
        .get_document_mut("profile")
        .unwrap()
        .get_document_mut("content")
        .unwrap()
        .insert("runtime_image", other.plan.spec.image.uri.as_str());
    assert!(quarantined_blocks_target(&profile_match, &other));

    let mut profile_bad_type = marked.clone();
    record_mut(&mut profile_bad_type)
        .get_document_mut("profile")
        .unwrap()
        .get_document_mut("content")
        .unwrap()
        .insert("runtime_image", 42_i32);
    assert!(quarantined_blocks_target(&profile_bad_type, &other));

    let mut no_native_pool = marked.clone();
    home_mut(&mut no_native_pool).insert("native_pool", Bson::Null);
    assert!(quarantined_blocks_target(&no_native_pool, &other));

    let mut unclaimed = marked.clone();
    native_pool_mut(&mut unclaimed).insert("claim", Bson::Null);
    assert!(quarantined_blocks_target(&unclaimed, &other));

    let mut cleaned_without_cleanup = unclaimed;
    native_pool_mut(&mut cleaned_without_cleanup).insert("cleaned", true);
    assert!(quarantined_blocks_target(&cleaned_without_cleanup, &other));

    let mut tampered_claim = marked.clone();
    native_pool_mut(&mut tampered_claim)
        .get_document_mut("claim")
        .unwrap()
        .get_document_mut("request")
        .unwrap()
        .get_document_mut("pool")
        .unwrap()
        .insert("uid", "tampered-uid");
    assert!(quarantined_blocks_target(&tampered_claim, &other));

    let mut homeless_active = marked;
    lifecycle_mut(&mut homeless_active).insert("home", Bson::Null);
    assert!(quarantined_blocks_target(&homeless_active, &other));
}

#[test]
fn retired_released_sandboxes_unblock_unless_runtime_or_cleanup_remains() {
    let (mut sandbox, old, _) = upgraded();
    let other = disjoint_target(&old, false, 'c');

    sandbox.status = SandboxStatus::Retired;
    sandbox.retired_at = Some(layer2_core::now_rfc3339());
    sandbox.runtime = None;
    {
        let home = sandbox.lifecycle.home.as_mut().unwrap();
        let native = home.native_pool.as_mut().unwrap();
        native.cleanup = Some(NativePoolCleanup {
            request: native.request.clone(),
            claim: native.claim.clone(),
            members: vec![],
        });
        native.cleaned = true;
        home.released = true;
    }
    sandbox.validate().unwrap();
    let mut retired_doc = crate::store::sandboxes::sandbox_document(&sandbox, 0).unwrap();
    retired_doc.insert(
        crate::store::sandbox_quarantine::FIELD,
        doc! {"reason": "invalid_retained_sandbox", "detected_at": layer2_core::now_rfc3339()},
    );
    assert!(!quarantined_blocks_target(&retired_doc, &old));
    assert!(!quarantined_blocks_target(&retired_doc, &other));

    let mut released_with_runtime = retired_doc.clone();
    lifecycle_mut(&mut released_with_runtime).insert(
        "suspended_runtime",
        serialize_to_bson(&RuntimeBinding {
            boot_id: None,
            runtime_id: "rt_leftover".into(),
            runtime_version: "registry.example/runtime@sha256:other".into(),
            provision_generation: Some(1),
            bound_at: layer2_core::now_rfc3339(),
        })
        .unwrap(),
    );
    assert!(quarantined_blocks_target(&released_with_runtime, &other));

    let mut released_uncleaned = retired_doc.clone();
    native_pool_mut(&mut released_uncleaned).insert("cleaned", false);
    assert!(quarantined_blocks_target(&released_uncleaned, &other));

    let mut released_missing_cleanup = retired_doc.clone();
    native_pool_mut(&mut released_missing_cleanup).insert("cleanup", Bson::Null);
    assert!(quarantined_blocks_target(&released_missing_cleanup, &old));
    assert!(quarantined_blocks_target(&released_missing_cleanup, &other));

    // Cleanup receipt with mismatched claim UID, mismatched name, or missing claim must hold.
    for (field, value) in [
        ("uid", Bson::String("wrong-claim-uid".into())),
        ("name", Bson::String("wrong-claim-name".into())),
    ] {
        let mut wrong_claim = retired_doc.clone();
        native_pool_mut(&mut wrong_claim)
            .get_document_mut("cleanup")
            .unwrap()
            .get_document_mut("claim")
            .unwrap()
            .insert(field, value);
        assert!(quarantined_blocks_target(&wrong_claim, &old), "{field}");
        assert!(quarantined_blocks_target(&wrong_claim, &other), "{field}");
    }
    let mut cleanup_missing_claim = retired_doc.clone();
    native_pool_mut(&mut cleanup_missing_claim)
        .get_document_mut("cleanup")
        .unwrap()
        .insert("claim", Bson::Null);
    assert!(quarantined_blocks_target(&cleanup_missing_claim, &old));
    assert!(quarantined_blocks_target(&cleanup_missing_claim, &other));

    let mut retired_homeless = retired_doc;
    lifecycle_mut(&mut retired_homeless).insert("home", Bson::Null);
    assert!(!quarantined_blocks_target(&retired_homeless, &old));
    assert!(!quarantined_blocks_target(&retired_homeless, &other));
}
