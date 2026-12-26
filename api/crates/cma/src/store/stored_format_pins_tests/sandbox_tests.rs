use super::*;
use crate::store::sandboxes::{read_sandbox, sandbox_document};
use layer2_core::ids::{SandboxId, SandboxProfileId, ServiceId, SubjectId};
use layer2_core::profiles::{
    AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::*;

pub(super) fn sandbox_fixture() -> Sandbox {
    let content = SandboxProfileContent {
        runtime_image: None,
        cpu_millis: 1_000,
        memory_mib: 2_048,
        service_scopes: vec![ServiceId::new("fixture-service")],
        agent_provider: AgentProvider::Codex,
        model_access: ModelAccess::ChronoaiManaged,
        max_workspaces: 4,
        max_agents_per_workspace: 4,
        workspace_profiles: vec![],
        software_install_commands: vec![],
        environment_variables: vec![],
    };
    Sandbox {
        id: SandboxId("sbx_format_pin".into()),
        owner: SubjectId("sub_format_pin".into()),
        name: "format pin".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_format_pin".into()),
            revision: 1,
            digest: "fixture-digest".into(),
            always_on: None,
            content,
        },
        status: SandboxStatus::Provisioning,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            reaches: vec![ServiceId::new("fixture-service")],
            service_grants: vec![],
            service_scope: None,
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    }
}

pub(super) fn minimal_row() -> Document {
    let profile = doc! {
        "id":"sbp_format_pin", "revision":1_i64, "digest":"fixture-digest",
        "content":{
            "cpu_millis":1000_i64, "memory_mib":2048_i64, "nyxid_services":["fixture-service"],
            "agent_provider":"codex", "model_access":"chronoai_managed",
            "max_workspaces":4_i32, "max_agents_per_workspace":4_i32, "workspace_profiles":[],
            "software_install_commands":[], "environment_variables":[]
        }
    };
    let record = doc! {
        "id":"sbx_format_pin", "owner":"sub_format_pin", "name":"format pin",
        "origin":{"type":"manual"}, "profile":profile, "status":"provisioning",
        "credential":{"reaches":["fixture-service"],"key_generation":0_i64,
            "delivered":false,"revoke_debt":[],"sign_in":"not_required"},
        "work":{"ready_at":NOW, "next_fence":1_i64,"attempts":0_i64},
        "limits":{"max_workspaces":4_i32,"max_agents_per_workspace":4_i32},
        "lifecycle":{"next_authority":1_i64,"runtime_generation_high_water":0_i64,
            "checkpoints":{"latest":null,"previous":null},"rotation":{"rotations":0_i64}},
        "last_activity_at":NOW, "created_at":NOW, "updated_at":NOW, "revision":1_i64,
    };
    doc! {
        "_id":"sbx_format_pin", "document_schema_version":1_i64, "owner":"sub_format_pin",
        "name":"format pin", "origin_type":"manual","origin_launch_id":null,
        "origin_operation_id":null, "admission_name":null, "admission_fingerprint":null,
        "status":"provisioning", "runtime_version":null, "updated_at":NOW, "retired_at":null,
        "purge_after":null, "work_pending":false, "work_ready_at":NOW, "work_lease_expires_at":null,
        "revision":1_i64, "last_seq":9_i64, "record":record,
    }
}

fn record(row: &mut Document) -> &mut Document {
    row.get_document_mut("record").unwrap()
}

fn check(value: Sandbox, fixture: Document) {
    assert_bytes("sandbox", sandbox_document(&value, 9).unwrap(), &fixture);
    assert_eq!(read_sandbox(&from_bytes(&fixture)).unwrap(), value);
}

fn check_retained_home_status(mut value: Sandbox, mut row: Document) {
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest};
    const REQUEST: &str = "30351f1e0089b559d4c594016408c3c49ae8838a4ca5ab4d7521f775b79d96a9";
    const IDENTITY: &str = "rYsTkABDXkNqDAaYqODb7KnjzUc8w8uyQeI6DoJ9pCM";
    value.lifecycle.home = Some(Box::new(SandboxHome {
        request: HomeVolumeRequest {
            volume_id: "volume".into(),
            sandbox_id: value.id.to_string(),
            policy: HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "sample".into(),
                capacity_gib: 2,
                template_name: "template".into(),
                template_generation: "seed".into(),
            },
            scope: None,
        },
        receipt: Some(HomeVolumeReceipt {
            native_authority: None,
            volume_id: "volume".into(),
            request_sha256: REQUEST.into(),
            storage_reference: "reference".into(),
            storage_generation: "generation".into(),
        }),
        released: false,
        native_pool: None,
    }));
    value.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: IDENTITY.into(),
        source_generation: 3,
        resume_pause: None,
    }));
    value.lifecycle.runtime_generation_high_water = 3;
    record(&mut row).insert(
        "lifecycle",
        doc! {
            "next_authority":1_i64,
            "home":{"request":{"volume_id":"volume","sandbox_id":"sbx_format_pin",
                "policy":{"storage_class":"sample","capacity_gib":2_i64,"template_name":"template","template_generation":"seed"}},
                "receipt":{"volume_id":"volume","request_sha256":REQUEST,"storage_reference":"reference","storage_generation":"generation"},
                "released":false},
            "home_recovery":{"home_identity":IDENTITY,"source_generation":3_i64},
            "runtime_generation_high_water":3_i64,
            "checkpoints":{"latest":null,"previous":null},"rotation":{"rotations":0_i64}
        },
    );
    let (kind, tag, deadline) = match value.status {
        SandboxStatus::Pausing => (MajorOpKind::PauseSandbox, "pause_sandbox", 30100_i64),
        SandboxStatus::Reviving => (MajorOpKind::ReviveSandbox, "revive_sandbox", 480100),
        SandboxStatus::Rotating => (
            MajorOpKind::UpdateSandboxImage,
            "update_sandbox_image",
            120100,
        ),
        SandboxStatus::Paused => {
            row.insert("runtime_generation", 3_i64);
            check(value, row);
            return;
        }
        _ => unreachable!(),
    };
    value.hydrate_operation_lease(Some(lease(kind)));
    assert_bytes(tag, sandbox_document(&value, 9).unwrap(), &row);
    let mut stored = lease_fixture(tag);
    stored.insert("deadline_at_ms", deadline);
    row.insert("op_lease", stored);
    assert_eq!(read_sandbox(&from_bytes(&row)).unwrap(), value);
}

#[test]
fn sandbox_envelope_and_ordinary_work_versions() {
    check(sandbox_fixture(), minimal_row());
    for (renewed, proof, version) in [(true, false, 3_i64), (false, true, 4), (true, true, 4)] {
        let mut value = sandbox_fixture();
        let mut fixture = minimal_row();
        fixture.insert("document_schema_version", version);
        let mut work = doc! {};
        if renewed {
            value.work.authority_protocol = Some(store::WorkAuthorityProtocol::RenewedV1);
            work.insert("authority_protocol", "renewed_v1");
        }
        if proof {
            value.work.prepared_installation_digest = Some("a".repeat(64));
            work.insert("prepared_installation_digest", "a".repeat(64));
        }
        work.extend(doc! {"ready_at":NOW,"next_fence":1_i64,"attempts":0_i64});
        record(&mut fixture).insert("work", work);
        check(value, fixture);
    }
}

#[test]
fn sandbox_status_tags_are_exhaustive() {
    for (status, tag) in tags!(SandboxStatus {
        Provisioning=>"provisioning", Active=>"active", Pausing=>"pausing", Paused=>"paused",
        Reviving=>"reviving", Rotating=>"rotating", Retiring=>"retiring", Failed=>"failed", Retired=>"retired",
    }) {
        let mut value = sandbox_fixture();
        value.status = status;
        let mut fixture = minimal_row();
        fixture.insert("status", tag);
        let expected = record(&mut fixture);
        expected.insert("status", tag);
        if status == SandboxStatus::Failed {
            value.failure = Some(failure());
            insert_after(
                expected,
                "status",
                "failure",
                doc! {"class":"fixture_failure","detail":"synthetic detail"},
            );
            // Keep both adjacent options present to detect a swap.
            value.runtime = Some(RuntimeBinding {
                boot_id: None,
                runtime_id: "runtime".into(),
                runtime_version: "v1".into(),
                provision_generation: None,
                bound_at: NOW.into(),
            });
            insert_after(
                expected,
                "failure",
                "runtime",
                doc! {"runtime_id":"runtime","runtime_version":"v1","bound_at":NOW},
            );
            fixture.insert("runtime_version", "v1");
        } else if status == SandboxStatus::Retired {
            value.retired_at = Some(NOW.into());
            value.purge_after = Some("later".into());
            expected.remove("revision");
            expected.extend(doc! {"retired_at":NOW, "purge_after":"later", "revision":1_i64});
            fixture.insert("retired_at", NOW);
            fixture.insert("purge_after", "later");
        }
        if status == SandboxStatus::Active {
            fixture.insert("runtime_generation", Bson::Null);
        }
        // Numbered transitions require a retained home and a separate operation lease.
        if matches!(
            status,
            SandboxStatus::Paused
                | SandboxStatus::Pausing
                | SandboxStatus::Reviving
                | SandboxStatus::Rotating
        ) {
            check_retained_home_status(value, fixture);
        } else {
            check(value, fixture);
        }
    }
}

#[test]
fn origin_and_admission_fields_survive_the_image_schema_versions() {
    use crate::store::sandboxes::admitted_sandbox_document;
    use store::SandboxAdmissionName;
    use SandboxRuntimeImageOrigin::*;

    // SHA-256 digests of only these synthetic profile and admission literals.
    // Keep them fixed so changing the profile or replay identity is visible.
    for (image, version, tag) in [
        (None, 1_i64, ""),
        (Some(ManagedDesktop), 6, "managed_desktop"),
        (Some(UserSelected), 6, "user_selected"),
        (Some(ManagedMachine), 7, "managed_machine"),
    ] {
        let mut value = sandbox_fixture();
        let mut row = minimal_row();
        row.insert("document_schema_version", version);
        value.lifecycle.runtime_image_origin = image;
        let (name, fingerprint) = if image.is_some() {
            value.origin = SandboxOrigin::Lifecycle {
                operation_id: "operation".into(),
            };
            value.profile.digest =
                "d07115ad46433cc28c9a4dc7a4c99a0576eb9a8bab508a8304a85bf37bb3d2a7".into();
            value.profile.content.runtime_image = Some("image".into());
            row.insert("origin_operation_id", "operation");
            let body = record(&mut row);
            body.get_document_mut("lifecycle")
                .unwrap()
                .insert("runtime_image_origin", tag);
            body.get_document_mut("profile").unwrap().insert("content",doc! {
                "cpu_millis":1000_i64,"memory_mib":2048_i64,"runtime_image":"image",
                "nyxid_services":["fixture-service"],"agent_provider":"codex","model_access":"chronoai_managed",
                "max_workspaces":4_i32,"max_agents_per_workspace":4_i32,"workspace_profiles":[],
                "software_install_commands":[],"environment_variables":[]
            });
            (
                SandboxAdmissionName::Exact("format pin".into()),
                "41bc543745ac0c695001caf78de429a1e400cdcaa146634df357c28863ac413a",
            )
        } else {
            value.origin = SandboxOrigin::Trigger {
                launch_id: "launch".into(),
            };
            value.profile.digest =
                "38f41a46234d7dfd886705b4394465f6435d51581d698236f0c71cdaebf901f6".into();
            row.insert("origin_launch_id", "launch");
            (
                SandboxAdmissionName::Allocate("format pin".into()),
                "3704b9d969fd4537c781da86dfd406d36671f0b533133c86f065facd21e592f3",
            )
        };
        let origin = match &value.origin {
            SandboxOrigin::Manual => unreachable!("covered by the ordinary envelope"),
            SandboxOrigin::Trigger { launch_id: _ } => doc! {"type":"trigger","launch_id":"launch"},
            SandboxOrigin::Lifecycle { operation_id: _ } => {
                doc! {"type":"lifecycle","operation_id":"operation"}
            }
        };
        row.insert("origin_type", origin.get_str("type").unwrap());
        record(&mut row).insert("origin", origin);
        record(&mut row)
            .get_document_mut("profile")
            .unwrap()
            .insert("digest", &value.profile.digest);
        let mode = match &name {
            SandboxAdmissionName::Allocate(_) => "allocate",
            SandboxAdmissionName::Exact(_) => "exact",
        };
        row.insert("admission_name", doc! {"mode":mode,"value":"format pin"});
        row.insert("admission_fingerprint", fingerprint);
        let actual = admitted_sandbox_document(&value, 9, &name, fingerprint).unwrap();
        assert_bytes("admitted sandbox", actual, &row);
        assert_eq!(read_sandbox(&from_bytes(&row)).unwrap(), value);
        row.insert("document_schema_version", version as i32);
        assert_eq!(read_sandbox(&from_bytes(&row)).unwrap(), value);
    }
}

#[test]
fn retained_sandbox_rows_restore_pre_lifecycle_defaults_and_legacy_steps() {
    let mut older = minimal_row();
    older.remove("origin_operation_id");
    older.insert("document_schema_version", 1_i32);
    record(&mut older).remove("lifecycle");
    assert_eq!(
        read_sandbox(&from_bytes(&older)).unwrap(),
        sandbox_fixture()
    );
    for step in [
        "provision_runtime",
        "run_install",
        "mint_initial_credential",
        "deliver_initial_credential",
        "activate",
        "wait_for_credential_rotation",
        "mint_rotated_credential",
        "deliver_rotated_credential",
        "revoke_rotated_credential",
        "finish_credential_rotation",
        "run_lifecycle_operation",
        "stop_agents",
        "revoke_retirement_credentials",
        "teardown_runtime",
        "mark_retired",
        "retry_retired_revocations",
        "wait_for_purge",
        "purge",
        "none",
    ]
    .map(|kind| doc! {"kind":kind})
    .into_iter()
    .chain([
        doc! {"kind":"create_profile_workspace","index":3_i32},
        doc! {"kind":"create_profile_workspace","index":3_i64},
    ]) {
        let mut row = minimal_row();
        row.insert("work_pending", true);
        record(&mut row)
            .get_document_mut("work")
            .unwrap()
            .insert("step", step);
        assert_eq!(read_sandbox(&from_bytes(&row)).unwrap(), sandbox_fixture());
    }
}

pub(super) fn lease(kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(None, "operation".into(), kind, "first".into(), 100).unwrap()
}

pub(super) fn lease_fixture(kind: &str) -> Document {
    doc! {"op_id":"operation","op_kind":kind,"op_fence":1_i64,"owner_member":"first",
    "lease_until_ms":5100_i64,"deadline_at_ms":480100_i64,"phase":"executing"}
}

#[test]
fn operation_kinds_phases_and_takeover_fence_are_exhaustive() {
    use crate::store::work_schema::sandbox_operation_lease;
    for (kind, tag) in tags!(MajorOpKind {
        ClaimPreparedSandbox=>"claim_prepared_sandbox",ProvisionSandbox=>"provision_sandbox",
        CreateWorkspace=>"create_workspace",RemoveWorkspace=>"remove_workspace",StartAgent=>"start_agent",
        Turn=>"turn",StopAgent=>"stop_agent",RestartAgent=>"restart_agent",DeleteAgent=>"delete_agent",
        PauseSandbox=>"pause_sandbox",ReviveSandbox=>"revive_sandbox",UpdateSandboxImage=>"update_sandbox_image",
        RetireSandbox=>"retire_sandbox",
    }) {
        let mut value = lease(kind);
        // Isolate spelling and numeric representation from budget policy.
        value.deadline_at_ms = 480100;
        let fixture = lease_fixture(tag);
        check_fragment(tag, &value, &fixture);
        let row = from_bytes(&doc! {"op_lease":fixture});
        match kind {
            MajorOpKind::ClaimPreparedSandbox
            | MajorOpKind::ProvisionSandbox
            | MajorOpKind::PauseSandbox
            | MajorOpKind::ReviveSandbox
            | MajorOpKind::UpdateSandboxImage
            | MajorOpKind::RetireSandbox => {
                assert_eq!(sandbox_operation_lease(&row).unwrap(), Some(value))
            }
            _ => assert!(sandbox_operation_lease(&row).is_err()),
        }
    }
    for (phase, tag) in
        tags!(OpExecPhase {Executing=>"executing",FencingRollback=>"fencing_rollback"})
    {
        let mut value = lease(MajorOpKind::ReviveSandbox)
            .take_over("second".into(), 6100)
            .unwrap();
        value.phase = phase;
        let fixture = doc! {"op_id":"operation","op_kind":"revive_sandbox","op_fence":2_i64,
        "admitted_fence":1_i64,"owner_member":"second","lease_until_ms":11100_i64,
        "deadline_at_ms":480100_i64,"phase":tag};
        check_fragment(tag, &value, &fixture);
        let mut row = minimal_row();
        row.insert("op_lease", fixture);
        row.insert("rollback_image", "original");
        row.insert(
            "pending_followup_update",
            format!("fixture@sha256:{}", "a".repeat(64)),
        );
        row.insert("owner_slot_released", true);
        let mut expected = sandbox_fixture();
        expected.hydrate_operation_lease(Some(value));
        expected
            .hydrate_pending_followup_update(Some(format!("fixture@sha256:{}", "a".repeat(64))))
            .unwrap();
        expected.lifecycle.rollback_image = Some("original".into());
        expected.lifecycle.owner_slot_released = true;
        assert_eq!(read_sandbox(&from_bytes(&row)).unwrap(), expected);
        // Hydrated fields must never be copied into record.lifecycle.
        assert_bytes(
            "hydrated",
            sandbox_document(&expected, 9).unwrap(),
            &minimal_row(),
        );
        row.get_document_mut("op_lease")
            .unwrap()
            .insert("op_fence", 2_i32);
        assert_eq!(read_sandbox(&from_bytes(&row)).unwrap(), expected);
    }
}

#[test]
fn bound_runtime_and_work_lease_are_projected_into_the_envelope() {
    let mut sandbox = sandbox_fixture();
    sandbox.status = SandboxStatus::Active;
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "v1".into(),
        provision_generation: Some(3),
        bound_at: NOW.into(),
    });
    sandbox.lifecycle.runtime_generation_high_water = 3;
    sandbox.work.lease = Some(SandboxWorkLease {
        holder: "worker".into(),
        fence: 1,
        expires_at: "later".into(),
    });
    sandbox.work.next_fence = 2;
    let mut row = minimal_row();
    row.insert("runtime_generation", 3_i64);
    row.insert("runtime_version", "v1");
    row.insert("status", "active");
    row.insert("work_pending", true);
    row.insert("work_lease_expires_at", "later");
    let stored = record(&mut row);
    stored.insert("status", "active");
    insert_after(
        stored,
        "status",
        "runtime",
        doc! {"runtime_id":"runtime","runtime_version":"v1",
        "provision_generation":3_i64,"bound_at":NOW},
    );
    stored
        .get_document_mut("lifecycle")
        .unwrap()
        .insert("runtime_generation_high_water", 3_i64);
    let work = stored.get_document_mut("work").unwrap();
    work.insert("next_fence", 2_i64);
    work.insert(
        "lease",
        doc! {"holder":"worker","fence":1_i64,"expires_at":"later"},
    );
    check(sandbox, row);
}

fn insert_after(row: &mut Document, after: &str, name: &str, field: Document) {
    for (key, value) in std::mem::take(row) {
        let insert = key == after;
        row.insert(key, value);
        if insert {
            row.insert(name, field.clone());
        }
    }
    assert!(row.contains_key(name));
}

#[test]
fn populated_profile_work_and_credential_fields_have_fixed_order_and_widths() {
    let mut value = sandbox_fixture();
    value.profile.always_on = Some(false);
    value.profile.content.runtime_image = Some("image".into());
    value.profile.content.model_access = ModelAccess::OwnCredentials;
    let profile = doc! {
        "id":"sbp_format_pin","revision":1_i64,"digest":"fixture-digest","always_on":false,
        "content":{"cpu_millis":1000_i64,"memory_mib":2048_i64,"runtime_image":"image",
            "nyxid_services":["fixture-service"],"agent_provider":"codex","model_access":"own_credentials",
            "max_workspaces":4_i32,"max_agents_per_workspace":4_i32,"workspace_profiles":[],
            "software_install_commands":[],"environment_variables":[]}
    };
    check_fragment("profile", &value.profile, &profile);
    let work = SandboxWorkState {
        authority_protocol: Some(store::WorkAuthorityProtocol::RenewedV1),
        execution: Some(ProvisioningExecution {
            command_timeout_seconds: 20,
            total_timeout_seconds: 60,
            clone_depth: 10,
        }),
        prepared_installation_digest: Some("proof".into()),
        retirement_credential_recovery: Some(RetirementCredentialRecovery {
            newer_than_ms: 20,
            expected_scope: [2; 32],
            previous_token_generation: Some(3),
            authorization_updated: true,
            admitted: Some(RetirementAuthorityVersion {
                grant: [1; 16],
                scope: [2; 32],
                granted_at_ms: 21,
                token_generation: Some(4),
            }),
        }),
        ready_at: NOW.into(),
        next_fence: 2,
        attempts: 1,
        lease: Some(SandboxWorkLease {
            holder: "worker".into(),
            fence: 1,
            expires_at: "later".into(),
        }),
    };
    let expected = doc! {
        "authority_protocol":"renewed_v1",
        "execution":{"command_timeout_seconds":20_i64,"total_timeout_seconds":60_i64,"clone_depth":10_i64},
        "prepared_installation_digest":"proof",
        "retirement_credential_recovery":{"newer_than_ms":20_i64,"expected_scope":vec![2_i32;32],
            "previous_token_generation":3_i64,"authorization_updated":true,"admitted":{"grant":vec![1_i32;16],
                "scope":vec![2_i32;32],"granted_at_ms":21_i64,"token_generation":4_i64}},
        "ready_at":NOW,"next_fence":2_i64,"attempts":1_i64,"lease":{"holder":"worker","fence":1_i64,"expires_at":"later"}
    };
    check_fragment("work", &work, &expected);
    let authority = |generation| SandboxCredentialAuthority {
        generation,
        provider_key_id: "fixture".into(),
        provider_state_version: 3,
        issued_at: NOW.into(),
        expires_at: "later".into(),
        grant_fingerprint: "sample".into(),
    };
    let evidence = |generation: i64| {
        doc! {"generation":generation,"provider_key_id":"fixture","provider_state_version":3_i64,
        "issued_at":NOW,"expires_at":"later","grant_fingerprint":"sample"}
    };
    let credential = SandboxCredentialState {
        source: SandboxCredentialSource::Managed,
        reaches: vec![],
        service_grants: vec![SandboxServiceGrant {
            services: vec![],
            authorized_by: SubjectId("owner".into()),
            authorized_at: NOW.into(),
            credential_generation_floor: 1,
        }],
        service_scope: Some(SandboxServiceScopeRevision {
            revision: 2,
            services: vec![ServiceId::new("sample")],
            connection: Some(ServiceConnectionSelection {
                service: ServiceId::new("sample"),
                connection_id: "link".into(),
            }),
            authorized_by: SubjectId("owner".into()),
            authorized_at: NOW.into(),
            credential_generation_floor: 1,
            runtime: RuntimeBinding {
                boot_id: Some("boot".into()),
                runtime_id: "runtime".into(),
                runtime_version: "v1".into(),
                provision_generation: Some(3),
                bound_at: NOW.into(),
            },
            runtime_services: vec![],
        }),
        key_generation: 2,
        delivered: true,
        current: Some(authority(1)),
        pending: Some(authority(2)),
        revoke_debt: vec![SandboxRevokeDebt {
            provider_key_id: "old".into(),
            queued_at: NOW.into(),
        }],
        sign_in: SandboxSignInState::Required,
    };
    let expected = doc! {
        "reaches":[],"service_grants":[{"services":[],"authorized_by":"owner","authorized_at":NOW,"credential_generation_floor":1_i64}],
        "service_scope":{"revision":2_i64,"services":["sample"],"connection":{"service":"sample","connection_id":"link"},
            "authorized_by":"owner","authorized_at":NOW,"credential_generation_floor":1_i64,
            "runtime":{"boot_id":"boot","runtime_id":"runtime","runtime_version":"v1","provision_generation":3_i64,"bound_at":NOW},
            "runtime_services":[]},
        "key_generation":2_i64,"delivered":true,"current":evidence(1),"pending":evidence(2),
        "revoke_debt":[{"provider_key_id":"old","queued_at":NOW}],"sign_in":"required"
    };
    check_fragment("credential", &credential, &expected);
    let mut scope = credential.service_scope.unwrap();
    scope.connection = None;
    let mut sparse = expected.get_document("service_scope").unwrap().clone();
    sparse.remove("connection");
    check_fragment("scope without connection", &scope, &sparse);

    let mut recovery = work.retirement_credential_recovery.unwrap();
    let mut authority = recovery.admitted.take().unwrap();
    authority.token_generation = None;
    check_fragment(
        "authority without generation",
        &authority,
        &doc! {"grant":vec![1_i32;16],"scope":vec![2_i32;32],"granted_at_ms":21_i64},
    );
    recovery.previous_token_generation = None;
    recovery.authorization_updated = false;
    check_fragment(
        "recovery before admission",
        &recovery,
        &doc! {"newer_than_ms":20_i64,"expected_scope":vec![2_i32;32]},
    );
}

#[test]
fn each_credential_source_has_a_case() {
    use SandboxCredentialSource::*;
    for source in [
        Managed,
        ManagedConnection {
            initial: InitialServiceConnection {
                selection: ServiceConnectionSelection {
                    service: ServiceId::new("sample"),
                    connection_id: "link".into(),
                },
                requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
                repository: "example".into(),
            },
        },
        Provided {
            key_sha256: "sample".into(),
        },
        Binding {
            binding_id: "binding".into(),
            tool_endpoint: None,
        },
        Binding {
            binding_id: "binding".into(),
            tool_endpoint: Some("fixture".into()),
        },
    ] {
        let expected = match &source {
            Managed => doc! {"kind":"managed"},
            ManagedConnection { initial: _ } => {
                doc! {"kind":"managed_connection","initial":{"selection":{"service":"sample",
                "connection_id":"link"},"requirement":"private_repository_read","repository":"example"}}
            }
            Provided { key_sha256: _ } => doc! {"kind":"provided","key_sha256":"sample"},
            Binding {
                binding_id: _,
                tool_endpoint: None,
            } => doc! {"kind":"binding","binding_id":"binding"},
            Binding {
                binding_id: _,
                tool_endpoint: Some(_),
            } => doc! {"kind":"binding","binding_id":"binding","tool_endpoint":"fixture"},
        };
        check_fragment("credential source", &source, &expected);
    }
}

#[test]
fn nested_sandbox_tags_are_exhaustive() {
    use store::WorkAuthorityProtocol;
    verify_tags! {
        WorkAuthorityProtocol {RenewedV1=>"renewed_v1"},
        SandboxRuntimeImageOrigin {ManagedDesktop=>"managed_desktop",ManagedMachine=>"managed_machine",UserSelected=>"user_selected"},
        SandboxInterruptionCause {OutOfMemory=>"out_of_memory",RuntimeRestarted=>"runtime_restarted",RuntimeUnavailable=>"runtime_unavailable"},
        SandboxCheckpointCapturePhase {Capture=>"capture",ResumeWriters=>"resume_writers"},
        SandboxHomeRestoreEvidenceKind {Gone=>"gone",Deleting=>"deleting",Unbound=>"unbound",Present=>"present",Unreadable=>"unreadable"},
        SandboxSignInState {NotRequired=>"not_required",Required=>"required",Complete=>"complete"},
        RepositoryCredentialRequirement {PublicRepositoryWrite=>"public_repository_write",PrivateRepositoryRead=>"private_repository_read"},
        AgentProvider {Codex=>"codex"},
        ModelAccess {ChronoaiManaged=>"chronoai_managed",OwnCredentials=>"own_credentials"},
    }
}

#[test]
fn terminal_revive_receipt_hydrates_only_the_matching_fence() {
    use crate::store::work_schema::hydrate_sandbox_operation;
    let mut paused = sandbox_fixture();
    paused.status = SandboxStatus::Paused;
    let mut stored = lease_fixture("revive_sandbox");
    stored.insert("phase", "fencing_rollback");
    let mut row = doc! {"op_lease":stored,"op_committed_phase":"fencing_rollback",
    "op_terminal_result":{"op_fence":1_i64,"sha256":"a".repeat(64)},
    "op_revive_rollback_sha256":"b".repeat(64),"op_rollback_cause":"deadline"};
    hydrate_sandbox_operation(&mut paused, &from_bytes(&row)).unwrap();
    assert_eq!(
        paused.lifecycle.committed_revive_failure,
        Some((1, "sandbox_revive_timeout"))
    );
    row.insert("op_rollback_cause", "effect_refused");
    hydrate_sandbox_operation(&mut paused, &from_bytes(&row)).unwrap();
    assert_eq!(
        paused.lifecycle.committed_revive_failure,
        Some((1, "runtime_unavailable"))
    );
    row.get_document_mut("op_terminal_result")
        .unwrap()
        .insert("op_fence", 2_i64);
    hydrate_sandbox_operation(&mut paused, &from_bytes(&row)).unwrap();
    assert_eq!(paused.lifecycle.committed_revive_failure, None);
}
