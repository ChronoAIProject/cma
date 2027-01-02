use cma_core_store::startup_open::{
    matches_new_skill_pin, record_skills, resolved_skills, startup_attachment,
    startup_command_operation, startup_open_provenance, StartupSkillFailure,
    StartupWorktreeRefusal, INVALID_SKILL_PIN, RESOLVED_SKILLS,
};
use layer2_core::{
    profiles::SkillRef,
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError},
        ResolvedAgentSkill,
    },
};
use layer3_adapter::wire::v4::OpenAgentCompletePayload;
use mongodb::bson::{deserialize_from_bson, doc, serialize_to_bson, Bson, Document};
use serde_json::json;

#[test]
fn stored_skill_failure_keeps_its_tag_class_and_message() {
    for (failure, tag, class, detail) in [
        (
            StartupSkillFailure::Invalid,
            "invalid",
            "agent_skill_invalid",
            "Resolved Agent skill material is invalid",
        ),
        (
            StartupSkillFailure::Missing,
            "missing",
            "agent_skill_material_missing",
            "The retained Agent home has no pinned skill material",
        ),
        (
            StartupSkillFailure::NotFound,
            "not_found",
            "agent_skill_not_found",
            "An Agent profile skill is unavailable",
        ),
    ] {
        assert_eq!(
            serialize_to_bson(&failure).unwrap(),
            Bson::String(tag.into())
        );
        let decoded: StartupSkillFailure = deserialize_from_bson(Bson::String(tag.into())).unwrap();
        assert_eq!(decoded.public_failure().class, class);
        assert_eq!(decoded.public_failure().detail, detail);
    }
}

#[test]
fn retained_worktree_refusal_matches_only_the_startup_fencing_effect() {
    let mut lease: ActiveOpLease = serde_json::from_value(serde_json::json!({
        "op_id": "open",
        "op_kind": "start_agent",
        "op_fence": 5,
        "admitted_fence": 3,
        "owner_member": "holder",
        "lease_until_ms": 123,
        "deadline_at_ms": 456,
        "phase": "fencing_rollback"
    }))
    .unwrap();
    let mut refusal = StartupWorktreeRefusal {
        effect_key: lease
            .effect_keys("agt_test")
            .supervisor_operation_key("open_agent_complete")
            .to_string(),
        request_sha256: "A".repeat(64),
        detail: "retained".into(),
        observed_on_purge: true,
    };
    assert!(refusal.matches_open(&lease, "agt_test"));
    refusal.observed_on_purge = false;
    assert!(refusal.matches_open(&lease, "agt_test"));
    assert!(!refusal.matches_open(&lease, "agt_other"));
    lease.op_kind = MajorOpKind::RestartAgent;
    assert!(!refusal.matches_open(&lease, "agt_test"));
    lease.op_kind = MajorOpKind::StartAgent;
    lease.phase = OpExecPhase::Executing;
    assert!(!refusal.matches_open(&lease, "agt_test"));

    assert_eq!(refusal.failure().class, "agent_runtime_rejected");
    assert_eq!(
        refusal.failure().detail,
        "agent_worktree_checkout_retained: retained"
    );
}

pub(super) fn claim() -> AgentStartupClaim {
    let mut agent = super::retained_decisions::agent();
    agent.profile.content.skills = serde_json::from_value(json!([
        {"source":"ornn", "id":"skill-a", "version":"v1"}
    ]))
    .unwrap();
    let mut sandbox = super::retained_decisions::sandbox();
    sandbox.credential.delivered = false;
    sandbox.runtime = Some(
        serde_json::from_value(json!({
            "runtime_id":"runtime-abc", "runtime_version":"v4",
            "provision_generation":12, "boot_id":"0123456789abcdef0123456789abcdef",
            "bound_at":"2026-09-05T00:00:00Z"
        }))
        .unwrap(),
    );
    sandbox.lifecycle.runtime_generation_high_water = 12;
    sandbox.status = layer2_core::sandbox::SandboxStatus::Active;
    sandbox.retired_at = None;
    let mut home: layer2_core::sandbox::SandboxHome = serde_json::from_value(json!({
        "request":{
            "volume_id":"home_test", "sandbox_id":"sbx_lifecycle",
            "policy":{"storage_class":"standard", "capacity_gib":10,
                "template_name":"base", "template_generation":"v1"}
        }
    }))
    .unwrap();
    home.receipt = Some(layer3_adapter::HomeVolumeReceipt {
        native_authority: None,
        volume_id: "home_test".into(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "pvc-fixture".into(),
        storage_generation: "uid-fixture".into(),
    });
    sandbox.lifecycle.home = Some(Box::new(home));
    let workspace = serde_json::from_value(json!({
        "id":"wks_fixture", "sandbox_id":"sbx_lifecycle", "owner":"owner",
        "origin":{"type":"manual"},
        "profile":{"id":"wsp_fixture","revision":1,"digest":"profile","content":{
            "location":{"type":"directory","name":"workspace-test"},"name":"workspace-test"
        }},
        "name":"workspace-test","path":"/home/cma/workspace-test","source":{"type":"empty"},
        "resolved_commit":"base-14","status":"ready",
        "work":{"ready_at":"2026-09-05T00:00:00Z","next_fence":1,"attempts":0},
        "next_worktree_number":2,"created_at":"2026-09-05T00:00:00Z","revision":1
    }))
    .unwrap();
    let worktree = serde_json::from_value(json!({
        "id":"wkt_fixture","workspace_id":"wks_fixture","sandbox_id":"sbx_lifecycle","owner":"owner",
        "name":"wt-1","path":"/home/cma/workspace-test/.worktrees/wt-1","branch":"cma/wt-1",
        "base_commit":"base-14","status":"creating","agent_id":"agt_fixture","revision":1
    })).unwrap();
    AgentStartupClaim {
        lease: ActiveOpLease::successor(
            None,
            "start-test".into(),
            MajorOpKind::StartAgent,
            "holder".into(),
            1000,
        )
        .unwrap(),
        receiver_epoch: None,
        agent,
        sandbox,
        sandbox_fence: None,
        workspace,
        workspace_fence: None,
        worktree,
        first_command: None,
        first_command_hold: None,
        startup_open_payload: None,
    }
}

pub(super) fn payload(claim: &AgentStartupClaim) -> OpenAgentCompletePayload {
    serde_json::from_value(json!({
        "rt_op_id": claim.lease.effect_keys("agt_fixture").supervisor_operation_key("open_agent_complete").as_str(),
        "resources":{"agent_id":"agt_fixture","worktree":{"workspace":"workspace-test","name":"wt-1"},
            "base":"base-14","skills":[{"id":"skill-a","version":"v1","archive_sha256":"a".repeat(64),
            "name":"Runtime label","source_url":"https://example.test/skill"}]},
        "launch":{"program":"fixture"}
    })).unwrap()
}

pub(super) fn historical_skill() -> ResolvedAgentSkill {
    serde_json::from_value(json!({
        "source":"ornn","id":"skill-a","version":"v1","archive_sha256":"a".repeat(64)
    }))
    .unwrap()
}

#[test]
fn startup_skill_pin_reads_only_the_nested_non_null_bson_value() {
    assert_eq!(record_skills(&doc! {}), None);
    assert_eq!(
        record_skills(&doc! {"record": {"work": "wrong shape"}}),
        None
    );
    assert_eq!(
        record_skills(&doc! {"record": {"work": {"resolved_skills": Bson::Null}}}),
        None
    );
    assert_eq!(
        record_skills(&doc! {"record": {"resolved_skills": [1_i64]}}),
        None
    );
    assert_eq!(
        record_skills(&doc! {"record": {"work": {"resolved_skills": 7_i64}}}),
        Some(&Bson::Int64(7))
    );
    assert_eq!(
        record_skills(&doc! {"record": {"work": {"resolved_skills": []}}}),
        Some(&Bson::Array(vec![]))
    );
}

#[test]
fn startup_current_command_uses_the_live_admission_identity() {
    let claim = claim();
    let expected_effect = concat!(
        "c6942ea9e1150d9565b94c236a8ce6bf",
        "89147d77f69cffca2cbf04211062043e"
    );
    assert_eq!(
        startup_command_operation(
            &doc! {"startup_command_origin": -9_i32},
            &claim.agent,
            &claim.lease
        )
        .unwrap(),
        doc! {"op_id":"start-test","admission_key":expected_effect}
    );
}

#[test]
fn startup_provenance_requires_retained_runtime_boot_and_home() {
    let mut claim = claim();
    let runtime = startup_open_provenance(&claim).unwrap();
    assert_eq!(runtime.originating_fence, 1);
    assert_eq!(runtime.workspace_id.as_deref(), Some("wks_fixture"));
    assert_eq!(runtime.runtime.sandbox_id, "sbx_lifecycle");
    assert_eq!(runtime.runtime.generation, 12);
    assert_eq!(runtime.runtime.boot_id, "0123456789abcdef0123456789abcdef");
    assert_eq!(
        runtime.runtime.home_identity,
        "KvFLRF_mogOd5B4UG6PqhL2dqQ80WkqeT_pfq7rVvSM"
    );
    let home = claim.sandbox.lifecycle.home.as_mut().unwrap();
    home.receipt.as_mut().unwrap().volume_id = "different-volume".into();
    assert!(startup_open_provenance(&claim).is_none());
    claim.sandbox.runtime = None;
    assert!(startup_open_provenance(&claim).is_none());
}

#[test]
fn startup_attachment_preserves_the_order_and_signed_bson_types() {
    let mut claim = claim();
    let mut provenance = startup_open_provenance(&claim).unwrap();
    let mut proof = AgentStartupReady {
        agent_id: claim.agent.id.clone(),
        effect_key: "open-1".into(),
        open_request_sha256: "unused".into(),
        authority_fence: 17,
        runtime_generation: 19,
        conversation_id: "conv-3".into(),
        worktree_path: "unused".into(),
        worktree_branch: "unused".into(),
        worktree_base_commit: "unused".into(),
    };
    let attachment = startup_attachment(&claim, &proof, &provenance).unwrap();
    assert_eq!(
        attachment,
        doc! {
            "version":1_i64,"runtime_id":"runtime-abc","provision_generation":12_i64,
            "boot_id":"0123456789abcdef0123456789abcdef","rt_op_id":"open-1",
            "authority_fence":17_i64,"conversation_id":"conv-3","conversation_generation":19_i64,
            "stream_id":Bson::Null,
        }
    );
    assert_eq!(
        attachment.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "version",
            "runtime_id",
            "provision_generation",
            "boot_id",
            "rt_op_id",
            "authority_fence",
            "conversation_id",
            "conversation_generation",
            "stream_id",
        ]
    );
    proof.authority_fence = u64::MAX;
    provenance.runtime.generation = i64::MAX as u64 + 1;
    assert_eq!(
        startup_attachment(&claim, &proof, &provenance).unwrap_err(),
        "out of range integral type conversion attempted"
    );
    claim.sandbox.runtime = None;
    assert_eq!(
        startup_attachment(&claim, &proof, &provenance).unwrap_err(),
        "missing Agent startup runtime"
    );
}

#[test]
fn startup_legacy_skill_replay_preserves_source_and_rejects_pin_disagreement() {
    let mut claim = claim();
    let mut payload = payload(&claim);
    let historical = historical_skill();
    let validate = |refs: &[SkillRef], selected: &[ResolvedAgentSkill]| {
        assert_eq!(refs[0].id.as_str(), "skill-a");
        assert_eq!(selected, std::slice::from_ref(&historical));
        Ok::<_, ()>(())
    };
    assert_eq!(
        resolved_skills::<()>(&doc! {}, &claim.agent, &payload, None, validate).unwrap(),
        vec![historical.clone()]
    );
    payload.resources.skills[0].version = None;
    assert!(matches!(
        resolved_skills::<()>(&doc! {}, &claim.agent, &payload, None, |_, _| panic!(
            "missing version must refuse before validation"
        )),
        Err(SandboxStoreError::InvalidTransaction(INVALID_SKILL_PIN))
    ));
    payload.resources.skills[0].version = Some("v1".into());
    claim.agent.work.resolved_skills = Some(vec![historical.clone()]);
    let mut supplied = historical.clone();
    supplied.name = Some("different pin".into());
    assert!(matches!(
        resolved_skills::<()>(
            &doc! { (RESOLVED_SKILLS): [serialize_to_bson(&historical).unwrap()] },
            &claim.agent,
            &payload,
            Some(&[supplied]),
            |_, _| panic!("pin disagreement must refuse before validation")
        ),
        Err(SandboxStoreError::InvalidTransaction(INVALID_SKILL_PIN))
    ));
    assert!(matches!(
        resolved_skills::<()>(
            &doc! {(RESOLVED_SKILLS):Bson::Null},
            &claim.agent,
            &payload,
            Some(&[historical]),
            |_, _| panic!("invalid persisted pin must refuse before fallback")
        ),
        Err(SandboxStoreError::InvalidTransaction(INVALID_SKILL_PIN))
    ));
}

#[test]
fn startup_skill_replay_rejects_changed_payload_before_selection() {
    let mut claim = claim();
    claim.agent.work.resolved_skills = Some(vec![historical_skill()]);
    let provenance = startup_open_provenance(&claim).unwrap();
    let mut payload = payload(&claim);
    let mut row: Document = doc! {
        (RESOLVED_SKILLS): [serialize_to_bson(&historical_skill()).unwrap()],
        "startup_open_payload": serialize_to_bson(&payload).unwrap(),
        "startup_open_provenance": cma_kit_mongo::record_bson(&provenance).unwrap(),
    };
    let valid = |_: &[SkillRef], _: &[ResolvedAgentSkill]| Ok::<_, ()>(());
    assert!(matches_new_skill_pin(&row, &claim.agent, &claim, valid).unwrap());
    payload.resources.worktree.name = "wt-2".into();
    row.insert("startup_open_payload", serialize_to_bson(&payload).unwrap());
    assert!(
        !matches_new_skill_pin::<()>(&row, &claim.agent, &claim, |_, _| panic!(
            "foreign worktree"
        ))
        .unwrap()
    );
    row.insert("startup_open_payload", Bson::Null);
    row.remove("startup_open_provenance");
    assert!(matches!(
        matches_new_skill_pin(&row, &claim.agent, &claim, valid),
        Err(SandboxStoreError::Corrupt(_))
    ));
    claim.agent.work.resolved_skills = None;
    assert!(!matches_new_skill_pin(&row, &claim.agent, &claim, valid).unwrap());
}

/// The claim of a startup that runs on the replacement of its first Worktree.
pub(super) fn recovered_claim() -> AgentStartupClaim {
    let mut claim = claim();
    let mut old_worktree = claim.worktree.clone();
    old_worktree.id = layer2_core::WorktreeId("wkt_original".into());
    claim.agent.work.worktree_recoveries = serde_json::from_value(json!([{
        "operation_id":"recover-test","requested_by":"owner","admitted_at":"2026-09-05T00:00:00Z",
        "original_worktree":old_worktree,
        "original_failure":{"class":"agent_runtime_rejected","detail":"agent_worktree_checkout_retained: fixture"},
        "original_cleanup_debt":{"step":"add_worktree","operation_id":"add-original","request_sha256":"a".repeat(64)},
        "original_agent_revision":1,"original_log_sequence":1,"original_next_fence":3,
        "successor_worktree_id":"wkt_fixture"
    }])).unwrap();
    claim.lease = serde_json::from_value(json!({
        "op_id":"1d91c3b72672199f35fe3e1427908cdd95688314356e6be331beb8ee99140ae4","op_kind":"start_agent",
        "op_fence":7,"admitted_fence":4,"owner_member":"holder",
        "lease_until_ms":123,"deadline_at_ms":456,"phase":"executing"
    })).unwrap();
    claim
}

#[test]
fn recovered_startup_command_reuses_the_original_positive_int64_fence() {
    let claim = recovered_claim();
    let read = |operation, fence| {
        startup_command_operation(
            &doc! {"startup_command_origin":{"op_id":operation,"originating_fence":fence}},
            &claim.agent,
            &claim.lease,
        )
    };
    let expected_effect = concat!(
        "f747fb06d2d45e6b37ed5e472f91307f",
        "a6d52e2d5ce9e3a2d2da944c1d319cb6"
    );
    assert_eq!(
        read("start-original", Bson::Int64(3)).unwrap(),
        doc! {"op_id":"start-original","admission_key":expected_effect}
    );
    for (operation, fence) in [
        ("start-original", 0_i64),
        ("start-original", 4),
        ("start-original", 6),
        ("", 3),
    ] {
        assert!(
            matches!(read(operation, Bson::Int64(fence)), Err(SandboxStoreError::Corrupt(error))
            if error == "Invalid startup command origin: invalid recovered startup identity")
        );
    }
    assert!(
        matches!(read("start-original", Bson::Int64(-1)), Err(SandboxStoreError::Corrupt(error))
        if error == "Invalid startup command origin: out of range integral type conversion attempted")
    );
    assert!(
        matches!(read("start-original", Bson::Int32(3)), Err(SandboxStoreError::Corrupt(error))
        if error.starts_with("Invalid startup command origin: "))
    );
}

#[test]
fn startup_skill_replay_checks_exact_runtime_order_after_selection() {
    let claim = claim();
    let mut payload = payload(&claim);
    let first = historical_skill();
    let mut second = first.clone();
    second.id = layer2_core::SkillId::new("skill-b");
    let mut runtime_second = payload.resources.skills[0].clone();
    runtime_second.id = "skill-b".into();
    payload.resources.skills.push(runtime_second);
    let supplied = [first, second];
    let validate = |_: &[SkillRef], selected: &[ResolvedAgentSkill]| {
        assert_eq!(selected, supplied);
        Ok::<_, ()>(())
    };
    assert_eq!(
        resolved_skills(&doc! {}, &claim.agent, &payload, Some(&supplied), validate).unwrap(),
        supplied
    );
    payload.resources.skills.reverse();
    assert!(matches!(
        resolved_skills(&doc! {}, &claim.agent, &payload, Some(&supplied), validate),
        Err(SandboxStoreError::InvalidTransaction(INVALID_SKILL_PIN))
    ));
    payload.resources.skills.reverse();
    payload.resources.skills[1].id = "skill-c".into();
    assert!(matches!(
        resolved_skills(&doc! {}, &claim.agent, &payload, Some(&supplied), validate),
        Err(SandboxStoreError::InvalidTransaction(INVALID_SKILL_PIN))
    ));
    payload.resources.skills.truncate(1);
    assert!(matches!(
        resolved_skills(&doc! {}, &claim.agent, &payload, Some(&supplied), validate),
        Err(SandboxStoreError::InvalidTransaction(INVALID_SKILL_PIN))
    ));
}
