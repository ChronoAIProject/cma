use bson::{doc, Bson};
use cma_access::store_records::{policy_fields, projection_matches, share_document};
use cma_types::{
    resource_access::{
        AgentShareAudience, AgentShareLink, ResourceActor, ResourceOwner, ResourceSelector,
        ResourceShare, ShareMode,
    },
    AgentId, SandboxId, SubjectId,
};

#[test]
fn resource_indexes_preserve_authority_fields() {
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
