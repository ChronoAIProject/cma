use bson::doc;
use cma_access::store_discovery::{plan, DiscoveryKind, DiscoveryScope, DiscoverySource};
use cma_types::SubjectId;

#[test]
fn discovery_preserves_owned_and_shared_queries() {
    let owner = SubjectId("org_a".into());
    let recipient = SubjectId("person_a".into());
    let filter = doc! {"_id":{"$gt":"agt_1"}, "sandbox_id":"sbx_a"};
    let owned = plan(
        DiscoveryKind::Agent,
        &DiscoveryScope::Organization(&owner),
        "agents",
        &filter,
        200,
    );
    assert_eq!(
        owned.iter().map(|(source, _)| *source).collect::<Vec<_>>(),
        [
            DiscoverySource::Owner,
            DiscoverySource::SandboxShare,
            DiscoverySource::AgentShare
        ]
    );
    assert_eq!(
        owned[0].1,
        [
            doc! {"$match":{"owner_kind":"organization","owner_subject":"org_a"}},
            doc! {"$lookup":{
                "from":"agents","localField":"_id","foreignField":"sandbox_id",
                "pipeline":[{"$match":{"_id":{"$gt":"agt_1"},"sandbox_id":"sbx_a"}}],"as":"agent"
            }},
            doc! {"$unwind":"$agent"},
            doc! {"$replaceWith":"$agent"},
            doc! {"$group":{"_id":"$_id","agent":{"$first":"$$ROOT"}}},
            doc! {"$replaceWith":"$agent"},
            doc! {"$sort":{"_id":1}},
            doc! {"$limit":201_i64},
        ]
    );
    assert_eq!(
        owned[1].1[0],
        doc! {"$match":{"target_org_id":"org_a","revoked":false,"selector_kind":"sandbox"}}
    );
    assert_eq!(
        owned[1].1[1],
        doc! {"$lookup":{
            "from":"agents","localField":"selector_id","foreignField":"sandbox_id",
            "pipeline":[{"$match":{"_id":{"$gt":"agt_1"},"sandbox_id":"sbx_a"}}],"as":"agent"
        }}
    );
    assert_eq!(
        owned[2].1[0],
        doc! {"$match":{"target_org_id":"org_a","revoked":false,"selector_kind":"agent"}}
    );
    assert_eq!(
        owned[2].1[1],
        doc! {"$lookup":{
            "from":"agents","localField":"selector_id","foreignField":"_id",
            "pipeline":[{"$match":{"_id":{"$gt":"agt_1"},"sandbox_id":"sbx_a"}}],"as":"agent"
        }}
    );
    let no_memberships = DiscoveryScope::Shared {
        recipient: &recipient,
        organizations: &[],
    };
    let linked = plan(DiscoveryKind::Agent, &no_memberships, "agents", &doc! {}, 1);
    assert_eq!(
        linked.iter().map(|(source, _)| *source).collect::<Vec<_>>(),
        [DiscoverySource::SandboxShare, DiscoverySource::AgentShare]
    );
    assert_eq!(
        linked[1].1[0],
        doc! {"$match":{
            "$or":[
                {"target_org_id":{"$in":[]}},
                {"accepted_subjects":"person_a","$or":[
                    {"record.link.audience.kind":{"$in":["public","users"]}},
                    {"record.link.audience.organization_id":{"$in":[]}}
                ]}
            ],
            "revoked":false,
            "$nor":[{"record.owner.kind":"person","record.owner.subject":"person_a"}],
            "selector_kind":"agent"
        }}
    );
    assert!(plan(
        DiscoveryKind::Sandbox,
        &no_memberships,
        "boxes",
        &doc! {},
        1
    )
    .is_empty());

    let other_organization = SubjectId("org_b".into());
    let shared_organizations = [other_organization, owner.clone()];
    let shared_agents = DiscoveryScope::Shared {
        recipient: &recipient,
        organizations: &shared_organizations,
    };
    let agent_rows = plan(DiscoveryKind::Agent, &shared_agents, "agents", &doc! {}, 1);
    assert_eq!(
        agent_rows[0].1[0],
        doc! {"$match":{
            "$or":[
                {"target_org_id":{"$in":["org_b","org_a"]}},
                {"accepted_subjects":"person_a","$or":[
                    {"record.link.audience.kind":{"$in":["public","users"]}},
                    {"record.link.audience.organization_id":{"$in":["org_b","org_a"]}}
                ]}
            ],
            "revoked":false,
            "$nor":[{"record.owner.kind":"person","record.owner.subject":"person_a"}],
            "selector_kind":"sandbox"
        }}
    );

    let organizations = [owner];
    let shared = DiscoveryScope::Shared {
        recipient: &recipient,
        organizations: &organizations,
    };
    let retained = doc! {"retained_sandbox_quarantine":{"$exists":false}};
    let sandboxes = plan(DiscoveryKind::Sandbox, &shared, "boxes", &retained, 1);
    assert_eq!(
        sandboxes,
        [(
            DiscoverySource::SandboxShare,
            vec![
                doc! {"$match":{
                    "target_org_id":{"$in":["org_a"]},"revoked":false,"selector_kind":"sandbox",
                    "$nor":[{"record.owner.kind":"person","record.owner.subject":"person_a"}]
                }},
                doc! {"$lookup":{
                    "from":"boxes","localField":"selector_id","foreignField":"_id",
                    "pipeline":[{"$match":{"retained_sandbox_quarantine":{"$exists":false}}}],
                    "as":"sandbox"
                }},
                doc! {"$unwind":"$sandbox"},
                doc! {"$replaceWith":"$sandbox"},
                doc! {"$group":{"_id":"$_id","sandbox":{"$first":"$$ROOT"}}},
                doc! {"$replaceWith":"$sandbox"},
                doc! {"$sort":{"_id":1}},
                doc! {"$limit":2_i64},
            ]
        )]
    );
}
