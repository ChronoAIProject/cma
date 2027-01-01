use crate::sandbox::native_retire::{admit_retirement, RetireAdmission, RetireRequest};
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use crate::store::sandboxes::admitted_sandbox_document;
use cma_core_store::sandbox_storage::retirement_prefetch::sandbox_projection_stage;
use cma_core_store::sandbox_transactions::retirement_admission::retiring_sandbox;
use layer2_core::profiles::{content_digest, EnvironmentVariable};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName};
use layer2_core::sandbox::{
    RuntimeBinding, SandboxOrigin, SandboxRuntimeImageOrigin, SandboxStatus,
};
use mongodb::bson::{self, Document};

// Apply the retirement pipeline's $$REMOVE paths to the stored BSON row.
fn remove_field(row: &mut Document, path: &str) {
    if let Some((field, rest)) = path.split_once('.') {
        if let Ok(child) = row.get_document_mut(field) {
            remove_field(child, rest);
        }
    } else {
        row.remove(path);
    }
}

#[test]
fn retires_active_machine_with_its_original_admission_profile() {
    let mut fresh = crate::store::sandbox_admission_mongo_integration_tests::sandbox(
        "sbx_machine",
        "create-machine",
    );
    fresh.origin = SandboxOrigin::Lifecycle {
        operation_id: "create-machine".into(),
    };
    let home = native_home(&fresh.id);
    let image = home
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .uri
        .clone();
    let content = &mut fresh.profile.content;
    content.runtime_image = Some(image.clone());
    content.environment_variables.push(EnvironmentVariable {
        name: "CMA_MACHINE_INCLUDED".into(),
        value: "1".into(),
    });
    content.software_install_commands.push("true".into());
    fresh.profile.digest = content_digest(content).unwrap();
    let now = fresh.created_at.clone();
    let now_ms = bson::DateTime::parse_rfc3339_str(&now)
        .unwrap()
        .timestamp_millis();
    let name = SandboxAdmissionName::Exact(fresh.name.clone());
    let admission = SandboxAdmission::new(fresh, name, 4, now.clone()).unwrap();
    let mut active = admission.sandbox;
    active
        .transition(SandboxStatus::Active, now.clone(), None)
        .unwrap();
    active.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::ManagedMachine);
    active.lifecycle.runtime_generation_high_water = 1;
    active.lifecycle.home = Some(Box::new(home));
    active.runtime = Some(RuntimeBinding {
        boot_id: Some("b".repeat(32)),
        runtime_id: "machine-runtime".into(),
        runtime_version: image,
        provision_generation: Some(1),
        bound_at: now.clone(),
    });
    let create = ActiveOpLease::successor(
        None,
        "create-machine".into(),
        MajorOpKind::ClaimPreparedSandbox,
        "worker".into(),
        now_ms,
    )
    .unwrap();
    let taken_over = create.take_over("replacement".into(), now_ms + 1).unwrap();
    let guard = super::stored_guard(super::takeover_guards::create_guard(&taken_over, &active));
    let original_keys =
        layer2_core::DeterministicKeyTree::new(active.id.as_str(), "create-machine", 1);
    assert_eq!(guard.origin.sandbox_id, active.id);
    assert_eq!(guard.origin.owner_id, active.owner);
    assert_eq!(guard.origin.op_id, "create-machine");
    assert_eq!(guard.origin.op_fence, 1);
    assert_eq!(guard.origin.write_fence, 2);
    assert_eq!(
        guard.debt_key,
        original_keys.compensation_debt_key(layer2_core::CompensationDebtKind::CredentialRevoke)
    );
    assert_eq!(guard.mint_key, original_keys.credential_issuance_key());
    let mut row = admitted_sandbox_document(
        &active,
        2,
        &admission.name,
        &admission.admission_fingerprint,
    )
    .unwrap();
    row.insert("op_lease", bson::serialize_to_document(&create).unwrap());
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 7);

    for (path, expression) in sandbox_projection_stage().get_document("$set").unwrap() {
        assert_eq!(expression.as_str(), Some("$$REMOVE"));
        remove_field(&mut row, path);
    }
    let parent = cma_core_store::sandbox_transactions::retirement_seal::decode_retirement_parent(
        row,
        crate::store::sandboxes::read_sandbox,
    )
    .unwrap();
    let request = RetireRequest {
        sandbox_id: &active.id,
        owner: &active.owner,
        op_id: "retire-machine",
        member: "worker",
        now_ms,
    };
    let RetireAdmission::Seal(lease) =
        admit_retirement(&request, parent.status, parent.lease.as_ref()).unwrap()
    else {
        panic!("an active Machine must admit a new retirement");
    };
    let retiring = retiring_sandbox(parent.aggregate, lease, &now).unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    assert_eq!(retiring.revision, active.revision + 1);
    assert_eq!(retiring.profile, active.profile);
    assert_eq!(
        retiring.in_flight_operation().unwrap().op_kind,
        MajorOpKind::RetireSandbox
    );
}
