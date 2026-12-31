//! Indexed candidate queries for owned and shared resource inventories.
use bson::{doc, Document};
use cma_types::SubjectId;

use crate::rules::{discovery_filter, discovery_join, discovery_sources, DiscoveryFilter};
pub use crate::rules::{discovery_lookahead, DiscoveryKind, DiscoveryScope, DiscoverySource};

/// Build each independently bounded prefix in the order the store reads it.
/// The store compares complete candidate records before releasing the page.
// formal: blocked — Encode the candidate lookup and bounded prefix. | BSON | bson::doc! and format! encode the join fields, grouping and sort order. discovery_sources, discovery_filter, discovery_join and discovery_lookahead prove source order, recipient filters, join direction and the page bound. | store_discovery::discovery_preserves_owned_and_shared_queries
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
            let filter_plan = discovery_filter(kind, scope, source)
                .expect("discovery sources only select owner evidence for organizations");
            let admission = admission_filter(filter_plan);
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

// formal: blocked — Encode each source's indexed ownership, link or grant predicates. | BSON | bson::doc! encodes the predicates selected by discovery_filter. SubjectId::as_str and iteration project the retained identity fields. | store_discovery::discovery_preserves_owned_and_shared_queries
fn admission_filter(filter: DiscoveryFilter<'_>) -> Document {
    match filter {
        DiscoveryFilter::Owner(organization) => {
            doc! {"owner_kind":"organization","owner_subject":organization.as_str()}
        }
        DiscoveryFilter::OrganizationShare {
            organization,
            selector,
            revoked,
        } => {
            doc! {"target_org_id":organization.as_str(),"revoked":revoked,"selector_kind":selector}
        }
        DiscoveryFilter::SharedAgent {
            recipient,
            organizations,
            selector,
            revoked,
            direct_audiences,
        } => {
            let organizations: Vec<_> = organizations.iter().map(SubjectId::as_str).collect();
            let recipient = recipient.as_str();
            doc! {
                "$or":[
                    {"target_org_id":{"$in":&organizations}},
                    {"accepted_subjects":recipient, "$or":[
                        {"record.link.audience.kind":{"$in":[direct_audiences.0,direct_audiences.1]}},
                        {"record.link.audience.organization_id":{"$in":&organizations}}
                    ]}
                ],
                "revoked":revoked,
                "$nor":[{"record.owner.kind":"person","record.owner.subject":recipient}],
                "selector_kind":selector
            }
        }
        DiscoveryFilter::SharedSandbox {
            recipient,
            organizations,
            selector,
            revoked,
        } => {
            let organizations: Vec<_> = organizations.iter().map(SubjectId::as_str).collect();
            doc! {
                "target_org_id":{"$in":organizations},
                "revoked":revoked,
                "selector_kind":selector,
                "$nor":[{"record.owner.kind":"person","record.owner.subject":recipient.as_str()}]
            }
        }
    }
}
