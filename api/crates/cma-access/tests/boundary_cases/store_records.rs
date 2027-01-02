use bson::{doc, Bson};
use cma_access::store_records::{
    policy_fields, policy_sidecar_valid, projection_matches, share_document,
    PolicyOrganizationEvidence,
};
use cma_types::{
    resource_access::{
        AgentShareAudience, AgentShareLink, ResourceActor, ResourceOwner, ResourceSelector,
        ResourceShare, ShareMode,
    },
    AgentId, SandboxId, SubjectId,
};

#[test]
fn resource_indexes_preserve_authority_fields() {
    assert!(projection_matches(&doc! {}, &doc! {}));
    assert!(projection_matches(
        &doc! {"revision": 7_i64},
        &doc! {"revision": 7_i64}
    ));
    let projection = doc! {"owner_subject": "org_a", "revision": 7_i64, "record": "decoded"};
    assert!(projection_matches(
        &doc! {"owner_subject": "org_a", "revision": 7_i64, "record": "retained"},
        &projection
    ));
    for wrong in [
        doc! {"owner_subject": "org_a", "revision": 8_i64},
        doc! {"owner_subject": "org_b", "revision": 7_i64},
        doc! {"owner_subject": "org_a", "revision": 7_i32},
    ] {
        assert!(!projection_matches(&wrong, &projection));
    }
    let sandbox = SandboxId("sbx_a".into());
    let organization = ResourceOwner::Organization {
        subject: SubjectId("org_a".into()),
    };
    assert_eq!(
        policy_fields(&sandbox, &organization, 7, 1),
        doc! {"_id":"sbx_a","document_schema_version":1_i64,
        "owner_kind":"organization","owner_subject":"org_a","revision":7_i64}
    );

    let person = ResourceOwner::Person {
        subject: SubjectId("person_a".into()),
    };
    assert_eq!(
        policy_fields(&sandbox, &person, 8, 1),
        doc! {"_id":"sbx_a","document_schema_version":1_i64,
        "owner_kind":"person","owner_subject":"person_a","revision":8_i64}
    );

    let mut share = ResourceShare {
        id: "share_a".into(),
        owner: person,
        selector: ResourceSelector::Agent {
            agent_id: AgentId("agt_a".into()),
        },
        target_org_id: SubjectId("org_b".into()),
        link: None,
        mode: ShareMode::View,
        issuer_actor: ResourceActor::Human {
            subject: SubjectId("person_a".into()),
        },
        created_at: "2026-01-01T00:00:00Z".into(),
        revoked_at: None,
        revision: 8,
    };
    let payload = Bson::Document(doc! {"id":"share_a","schema":"fixture"});
    let expected = doc! {
        "_id":"share_a","document_schema_version":1_i64,"sandbox_id":"sbx_a",
        "selector_kind":"agent","selector_id":"agt_a","target_org_id":"org_b",
        "revoked":false,"revision":8_i64,"record":{"id":"share_a","schema":"fixture"}
    };
    assert_eq!(
        share_document(&sandbox, &share, 8, 1, payload.clone()),
        expected
    );
    let mut retained = expected.clone();
    retained.insert("record", "payload checked by decoder");
    retained.insert("additive_field", true);
    assert!(projection_matches(&retained, &expected));
    retained.insert("revoked", true);
    assert!(!projection_matches(&retained, &expected));
    retained.insert("revoked", false);
    retained.remove("selector_id");
    assert!(!projection_matches(&retained, &expected));

    share.selector = ResourceSelector::Sandbox {
        sandbox_id: sandbox.clone(),
    };
    share.target_org_id = SubjectId(String::new());
    share.revoked_at = Some("2026-01-02T00:00:00Z".into());
    share.link = Some(AgentShareLink {
        audience: AgentShareAudience::Public,
        token_sha256: "a".repeat(64),
        accepted_subjects: vec![SubjectId("person_z".into()), SubjectId("person_b".into())],
    });
    assert_eq!(
        share_document(&sandbox, &share, 9, 1, payload),
        doc! {
            "_id":"share_a","document_schema_version":1_i64,"sandbox_id":"sbx_a",
            "selector_kind":"sandbox","selector_id":"sbx_a","target_org_id":"",
            "revoked":true,"revision":9_i64,"record":{"id":"share_a","schema":"fixture"},
            "accepted_subjects":["person_z","person_b"]
        }
    );
}

#[test]
fn policy_authority_requires_matching_evidence_and_live_revision() {
    let sandbox = SandboxId("sbx_a".into());
    let owner = SubjectId("organization_a".into());
    let other = SubjectId("organization_b".into());
    let organization = ResourceOwner::Organization {
        subject: owner.clone(),
    };
    let person = ResourceOwner::Person {
        subject: owner.clone(),
    };
    let actor = ResourceActor::Human {
        subject: SubjectId("administrator".into()),
    };
    let time = "2026-01-02T03:04:05Z";
    let evidence = |subject| {
        Some(PolicyOrganizationEvidence {
            issuer: "https://identity.test",
            organization: subject,
            admitted_by: &actor,
            verified_at: time,
        })
    };
    assert!(policy_sidecar_valid(
        &sandbox,
        time,
        &organization,
        evidence(&owner),
        i64::MAX as u64
    ));
    assert!(!policy_sidecar_valid(
        &sandbox,
        time,
        &organization,
        evidence(&other),
        1
    ));
    assert!(!policy_sidecar_valid(
        &sandbox,
        time,
        &organization,
        None,
        1
    ));
    assert!(!policy_sidecar_valid(
        &sandbox,
        time,
        &person,
        evidence(&owner),
        1
    ));
    assert!(policy_sidecar_valid(&sandbox, time, &person, None, 1));
    assert!(!policy_sidecar_valid(
        &sandbox, "bad time", &person, None, 1
    ));
    assert!(!policy_sidecar_valid(&sandbox, time, &person, None, 0));
    assert!(!policy_sidecar_valid(
        &sandbox,
        time,
        &person,
        None,
        i64::MAX as u64 + 1
    ));
}

#[test]
fn policy_incarnation_needs_the_same_sandbox_creation_and_owner() {
    use cma_access::store_records::{policy_incarnation, PolicyIncarnation};

    let sandbox = SandboxId("sbx_a".into());
    let other_sandbox = SandboxId("sbx_b".into());
    let subject = SubjectId("owner_a".into());
    let other_subject = SubjectId("owner_b".into());
    let person = ResourceOwner::Person {
        subject: subject.clone(),
    };
    let organization = ResourceOwner::Organization {
        subject: subject.clone(),
    };
    let time = "2026-01-02T03:04:05Z";
    let classify = |owner, live_id, live_time, live_owner| {
        policy_incarnation(
            PolicyIncarnation {
                sandbox: &sandbox,
                created_at: time,
                owner,
            },
            live_id,
            live_time,
            live_owner,
        )
    };
    assert_eq!(classify(&person, &sandbox, time, &subject), Some(true));
    assert_eq!(
        classify(&organization, &sandbox, time, &subject),
        Some(false)
    );
    assert_eq!(classify(&person, &other_sandbox, time, &subject), None);
    assert_eq!(
        classify(&person, &sandbox, "2026-02-02T03:04:05Z", &subject),
        None
    );
    assert_eq!(classify(&person, &sandbox, time, &other_subject), None);
}

#[test]
fn retained_share_rows_must_match_the_exact_scope() {
    use cma_access::store_records::retained_scope_shares_valid;
    use cma_types::resource_access::{ResourceScope, SharingIsolation};

    let owner = ResourceOwner::Person {
        subject: SubjectId("owner".into()),
    };
    let sandbox = SandboxId("sbx_a".into());
    let scope = ResourceScope {
        sandbox_id: sandbox.clone(),
        agent_id: Some(AgentId("agt_a".into())),
        owner: owner.clone(),
        sharing_isolation: SharingIsolation::Unproved,
    };
    let mut share = scope_share_fixture("share_a", owner, sandbox);
    assert!(retained_scope_shares_valid(&scope, &[]));
    assert!(retained_scope_shares_valid(
        &scope,
        std::slice::from_ref(&share)
    ));
    let mut wrong = share.clone();
    wrong.selector = ResourceSelector::Agent {
        agent_id: AgentId("agt_b".into()),
    };
    assert!(!retained_scope_shares_valid(
        &scope,
        &[share.clone(), wrong]
    ));
    let mut wrong = share.clone();
    wrong.owner = ResourceOwner::Person {
        subject: SubjectId("another-owner".into()),
    };
    assert!(!retained_scope_shares_valid(
        &scope,
        &[share.clone(), wrong]
    ));
    share.created_at = "not a timestamp".into();
    assert!(!retained_scope_shares_valid(&scope, &[share]));
}

fn scope_share_fixture(id: &str, owner: ResourceOwner, sandbox: SandboxId) -> ResourceShare {
    ResourceShare {
        id: id.into(),
        owner,
        selector: ResourceSelector::Sandbox {
            sandbox_id: sandbox,
        },
        target_org_id: SubjectId("org".into()),
        link: None,
        mode: ShareMode::View,
        issuer_actor: ResourceActor::Human {
            subject: SubjectId("owner".into()),
        },
        created_at: "2026-01-02T03:04:05Z".into(),
        revoked_at: None,
        revision: 1,
    }
}

#[test]
fn scope_header_checks_capacity_policy_revision_and_duplicate_ids() {
    use cma_access::store_records::{scope_share_header, ScopeShareHeader};

    let mut shares: Vec<_> = (0..128)
        .map(|index| {
            scope_share_fixture(
                &format!("share_{index}"),
                ResourceOwner::Person {
                    subject: SubjectId("owner".into()),
                },
                SandboxId("sbx_a".into()),
            )
        })
        .collect();

    assert_eq!(scope_share_header(&[], None), ScopeShareHeader::Valid);
    assert_eq!(scope_share_header(&shares, Some(1)), ScopeShareHeader::Valid);
    assert_eq!(scope_share_header(&shares, None), ScopeShareHeader::Corrupt);

    shares[127].revision = 2;
    assert_eq!(scope_share_header(&shares, Some(1)), ScopeShareHeader::Corrupt);
    assert_eq!(scope_share_header(&shares, Some(2)), ScopeShareHeader::Valid);
    shares[127].id = shares[0].id.clone();
    assert_eq!(scope_share_header(&shares, Some(2)), ScopeShareHeader::Corrupt);

    shares.push(shares[127].clone());
    assert_eq!(scope_share_header(&shares, None), ScopeShareHeader::Capacity);
    assert_eq!(scope_share_header(&shares, Some(0)), ScopeShareHeader::Capacity);
}

#[test]
fn personal_scope_root_requires_the_exact_live_sandbox() {
    use cma_access::store_records::personal_scope_root_valid;
    use cma_types::resource_access::ResourceTarget;

    let sandbox = SandboxId("sbx_a".into());
    let owner = SubjectId("owner".into());
    let requested = ResourceTarget::Sandbox {
        sandbox_id: sandbox.clone(),
    };
    assert!(personal_scope_root_valid(&requested, &sandbox, &owner, 1));
    assert!(!personal_scope_root_valid(&requested, &sandbox, &owner, 0));
    assert!(!personal_scope_root_valid(
        &requested,
        &SandboxId("sbx_a ".into()),
        &owner,
        1,
    ));
    assert!(!personal_scope_root_valid(
        &requested,
        &sandbox,
        &SubjectId("\u{a0}".into()),
        1,
    ));
    let blank = SandboxId(" ".into());
    let blank_target = ResourceTarget::Sandbox {
        sandbox_id: blank.clone(),
    };
    assert!(!personal_scope_root_valid(&blank_target, &blank, &owner, 1));
    let other_kind = ResourceTarget::Agent {
        agent_id: AgentId(sandbox.0.clone()),
    };
    assert!(!personal_scope_root_valid(&other_kind, &sandbox, &owner, 1));
}

#[test]
fn personal_snapshot_fence_refuses_every_attached_child() {
    use cma_access::store_records::personal_snapshot_root_only;
    use cma_types::{WorkspaceId, WorktreeId};

    let workspace = WorkspaceId("workspace".into());
    let worktree = WorktreeId("tree".into());
    let agent = AgentId("agent".into());
    let cases = [
        (None, None, None, true),
        (Some(&workspace), None, None, false),
        (None, Some(&worktree), None, false),
        (None, None, Some(&agent), false),
        (Some(&workspace), Some(&worktree), Some(&agent), false),
    ];
    for (workspace, worktree, agent, expected) in cases {
        assert_eq!(personal_snapshot_root_only(workspace, worktree, agent), expected);
    }
}
