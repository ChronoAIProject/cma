//! MongoDB grant verification without environment or HTTP dependencies.
use mongodb::bson::{Bson, Document};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SharedSchemaPolicy {
    #[default]
    Isolated,
    SharedSchema,
}

/// The one cluster-wide privilege a service credential may hold: reading server
/// parameters. Account erasure reads `transactionLifetimeLimitSeconds` through
/// it. It confers no data, write or configuration authority, so only the exact
/// form is accepted: a grant of only `resource` and `actions`, a
/// `{cluster: true}` resource and exactly one action, `getParameter`.
// formal: core — Decode the grant document and delegate the read-only cluster getParameter rule. | authority_rules::accepts_readonly_get_parameter_privilege
pub fn is_readonly_get_parameter_privilege(grant: &Document) -> bool {
    let (Ok(resource), Ok(actions)) = (grant.get_document("resource"), grant.get_array("actions"))
    else {
        return false;
    };
    crate::authority_rules::accepts_readonly_get_parameter_privilege(
        grant.len(),
        resource.len(),
        matches!(resource.get("cluster"), Some(Bson::Boolean(true))),
        actions.len(),
        actions.first().and_then(Bson::as_str) == Some("getParameter"),
    )
}

/// Verify required operations against actual effective grants. A shared account
/// may access other collections in the selected database; cluster/global and
/// other-database authorities are still refused, except the exact read-only
/// `getParameter` privilege above. This does not rewrite grants.
pub fn verify_shared_schema(
    status: &Document,
    database: &str,
    required_role: &Document,
) -> Result<(), &'static str> {
    const INVALID: &str = "shared-schema MongoDB credential lacks the required database authority";
    let info = status.get_document("authInfo").map_err(|_| INVALID)?;
    if info
        .get_array("authenticatedUsers")
        .map_err(|_| INVALID)?
        .len()
        != 1
    {
        return Err(INVALID);
    }
    let mut grants = BTreeMap::<String, BTreeSet<String>>::new();
    for grant in info
        .get_array("authenticatedUserPrivileges")
        .map_err(|_| INVALID)?
    {
        let grant = grant.as_document().ok_or(INVALID)?;
        if is_readonly_get_parameter_privilege(grant) {
            continue;
        }
        let resource = grant.get_document("resource").map_err(|_| INVALID)?;
        if resource.len() != 2 || resource.get_str("db").ok() != Some(database) {
            return Err(INVALID);
        }
        let collection = resource.get_str("collection").map_err(|_| INVALID)?;
        for action in grant.get_array("actions").map_err(|_| INVALID)? {
            grants
                .entry(collection.into())
                .or_default()
                .insert(action.as_str().ok_or(INVALID)?.into());
        }
    }
    for grant in required_role.get_array("privileges").map_err(|_| INVALID)? {
        let grant = grant.as_document().ok_or(INVALID)?;
        let resource = grant.get_document("resource").map_err(|_| INVALID)?;
        if resource.len() != 2 || resource.get_str("db").ok() != Some(database) {
            return Err(INVALID);
        }
        let collection = resource.get_str("collection").map_err(|_| INVALID)?;
        for action in grant.get_array("actions").map_err(|_| INVALID)? {
            let action = action.as_str().ok_or(INVALID)?;
            if ![collection, ""]
                .iter()
                .any(|name| grants.get(*name).is_some_and(|set| set.contains(action)))
            {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}
