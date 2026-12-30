//! Indexed candidate queries for owned and shared resource inventories.
use bson::{doc, Document};
use cma_types::SubjectId;

use crate::rules::{discovery_join, discovery_sources};
pub use crate::rules::{discovery_lookahead, DiscoveryKind, DiscoveryScope, DiscoverySource};

/// Build each independently bounded prefix in the order the store reads it.
/// The store compares complete candidate records before releasing the page.
// formal: blocked — Encode the candidate lookup and bounded prefix. | BSON | bson::doc! and format! encode the join fields, grouping and sort order. discovery_sources, discovery_join and discovery_lookahead prove source order, join direction and the page bound. | store_discovery::discovery_preserves_owned_and_shared_queries
pub fn plan(
    kind: DiscoveryKind,
    scope: &DiscoveryScope<'_>,
    root_collection: &str,
    filter: &Document,
    limit: u16,
) -> Vec<(DiscoverySource, Vec<Document>)> {
    let limit = discovery_lookahead(limit);
    discovery_sources(kind, scope)
        .into_iter()
        .map(|source| {
            let admission = admission_filter(kind, scope, source);
            let (local, foreign, row) = discovery_join(kind, source);
            let row_path = format!("${row}");
            let pipeline = vec![
                doc! {"$match":admission},
                doc! {"$lookup":{"from":root_collection,"localField":local,"foreignField":foreign,"pipeline":[{"$match":filter.clone()}],"as":row}},
                doc! {"$unwind":&row_path},
                doc! {"$replaceWith":&row_path},
                doc! {"$group":{"_id":"$_id",(row):{"$first":"$$ROOT"}}},
                doc! {"$replaceWith":row_path},
                doc! {"$sort":{"_id":1}},
                doc! {"$limit":limit},
            ];
            (source, pipeline)
        })
        .collect()
}

// formal: blocked — Encode each source's indexed ownership, link or grant predicates. | BSON | bson::doc! encodes the predicates, and iterator projection converts typed subject IDs to BSON strings. discovery_sources proves which branch occurs for each scope. | store_discovery::discovery_preserves_owned_and_shared_queries
fn admission_filter(
    kind: DiscoveryKind,
    scope: &DiscoveryScope<'_>,
    source: DiscoverySource,
) -> Document {
    let selector = match source {
        DiscoverySource::Owner => {
            let DiscoveryScope::Organization(organization) = scope else {
                unreachable!("only an organization has owner evidence");
            };
            return doc! {"owner_kind":"organization","owner_subject":organization.as_str()};
        }
        DiscoverySource::SandboxShare => "sandbox",
        DiscoverySource::AgentShare => "agent",
    };
    match scope {
        DiscoveryScope::Organization(organization) => {
            doc! {"target_org_id":organization.as_str(),"revoked":false,"selector_kind":selector}
        }
        DiscoveryScope::Shared {
            recipient,
            organizations,
        } => {
            let organizations: Vec<_> = organizations.iter().map(SubjectId::as_str).collect();
            let recipient = recipient.as_str();
            match kind {
                DiscoveryKind::Agent => doc! {
                    "$or":[
                        {"target_org_id":{"$in":&organizations}},
                        {"accepted_subjects":recipient, "$or":[
                            {"record.link.audience.kind":{"$in":["public","users"]}},
                            {"record.link.audience.organization_id":{"$in":&organizations}}
                        ]}
                    ],
                    "revoked":false,
                    "$nor":[{"record.owner.kind":"person","record.owner.subject":recipient}],
                    "selector_kind":selector
                },
                DiscoveryKind::Sandbox => doc! {
                    "target_org_id":{"$in":organizations},
                    "revoked":false,
                    "selector_kind":selector,
                    "$nor":[{"record.owner.kind":"person","record.owner.subject":recipient}]
                },
            }
        }
    }
}
