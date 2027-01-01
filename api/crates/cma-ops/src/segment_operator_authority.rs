//! MongoDB role documents and connection privilege validation for Agent log operators.

use cma_service_auth::mongodb_authority::{verify_shared_schema, MongoAuthorityMode};
use mongodb::bson::{doc, Document};

use crate::segment_operator_authority_rules::{
    segment_operator_exact_grant, segment_operator_exact_scope, segment_operator_role_grants,
    SegmentAccess, SegmentGrant, SegmentRoleCollections,
};

// formal: core — Encode the ordered grant plan using the original BSON roles, privilege and resource fields. | segment_operator_authority_rules::segment_operator_role_grants
fn role_and_grants<'a>(
    database: &str,
    access: SegmentAccess,
    collections: &SegmentRoleCollections<'a>,
) -> (Document, Vec<SegmentGrant<'a>>) {
    let plan = segment_operator_role_grants(access, collections);
    let grants = plan.grants;
    let privileges: Vec<_> = grants
        .iter()
        .map(|grant| {
            doc! {
                "resource": {"db": database, "collection": grant.collection},
                "actions": grant.actions.to_vec(),
            }
        })
        .collect();
    let role = if plan.include_inventory {
        doc! {"createRole":"cma_am_log_operator","privileges":privileges,"roles":[]}
    } else {
        doc! {"createRole":"cma_am_log_operator","roles":[],"privileges":privileges}
    };
    (role, grants)
}

// formal: core — Encode the complete role plan without changing its scope or grant order. | segment_operator_authority_rules::segment_operator_role_grants
pub fn role(
    database: &str,
    access: SegmentAccess,
    collections: &SegmentRoleCollections<'_>,
) -> Document {
    role_and_grants(database, access, collections).0
}

// formal: core — Check the minimum shared schema authority, then apply exact grant checks in isolated mode. | segment_operator_authority_rules::segment_operator_exact_grant
pub fn verify(
    status: &Document,
    database: &str,
    mode: MongoAuthorityMode,
    access: SegmentAccess,
    collections: &SegmentRoleCollections<'_>,
) -> Result<(), &'static str> {
    let (required, grants) = role_and_grants(database, access, collections);
    verify_shared_schema(status, database, &required)
        .map_err(|_| "Agent log operator authority is insufficient")?;
    if !segment_operator_exact_scope(matches!(mode, MongoAuthorityMode::SharedSchema)) {
        return Ok(());
    }
    let info = status
        .get_document("authInfo")
        .map_err(|_| "operator authority malformed")?;
    for grant in info
        .get_array("authenticatedUserPrivileges")
        .map_err(|_| "operator grants malformed")?
    {
        let grant = grant.as_document().ok_or("operator grant malformed")?;
        let resource = grant
            .get_document("resource")
            .map_err(|_| "operator resource malformed")?;
        for action in grant
            .get_array("actions")
            .map_err(|_| "operator actions malformed")?
        {
            if !segment_operator_exact_grant(
                resource.len(),
                resource.get_str("db").ok(),
                resource.get_str("collection").ok(),
                database,
                action.as_str(),
                &grants,
            ) {
                return Err("operator credential has unreviewed authority");
            }
        }
    }
    Ok(())
}
