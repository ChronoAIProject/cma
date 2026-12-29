//! Check the approving key against the owner’s connections at decision time.
use super::*;
use layer2_core::{resource_access::ResourceOwner, SubjectId};
use std::collections::BTreeSet;

#[derive(Deserialize)]
pub(super) struct ApprovalKey {
    id: String,
    credential_source: serde_json::Value,
    purpose: String,
    scopes: String,
    is_active: bool,
    state_version: u64,
    expires_at: Option<String>,
    allow_all_services: bool,
    allow_all_nodes: bool,
    allow_auto_connected_services: bool,
    allowed_service_ids: Vec<String>,
    allowed_node_ids: Vec<String>,
}

impl ApprovalKey {
    pub(super) fn current(&self, key: &str) -> bool {
        let unique = |ids: &[String]| ids.iter().collect::<BTreeSet<_>>().len() == ids.len();
        self.id == key
            && self.credential_source == serde_json::json!({"type":"personal"})
            && self.purpose == "general"
            && self.is_active
            && self.state_version > 0
            && self.scopes.split_whitespace().any(|scope| scope == "proxy")
            && self.expires_at.as_ref().is_none_or(|expiry| {
                bson::DateTime::parse_rfc3339_str(expiry)
                    .is_ok_and(|t| t.to_system_time() > SystemTime::now())
            })
            && unique(&self.allowed_service_ids)
            && unique(&self.allowed_node_ids)
    }

    pub(super) fn covers(&self, plan: &scope_plan::ScopePlan, id: &str) -> bool {
        let Some(grant) = plan.approval_grant(id) else {
            return false;
        };
        let service = self.allowed_service_ids.iter().any(|s| s == id)
            || (grant.owned
                && (self.allow_all_services
                    || (self.allow_auto_connected_services && grant.automatic)));
        service
            && (self.allow_all_nodes
                || grant
                    .nodes
                    .iter()
                    .all(|node| self.allowed_node_ids.contains(node)))
    }
}

impl KeyIssuer {
    /// Check CMA and the recorded proposal against the validated route plan.
    pub(in crate::auth) async fn approval_scope(
        &self,
        owner: &SubjectId,
        token: &str,
        key: &str,
        services: &[ServiceId],
        cma: &str,
        requested: &[String],
    ) -> Result<(), KeyIssuerError> {
        use super::super::provider_http::{read_json, ProviderReadError};
        let refused = KeyIssuerError::UnexpectedAuthority;
        let rows = self.service_rows(USER_SERVICES_PATH, token).await?;
        if services.iter().any(|s| {
            rows.iter()
                .filter(|row| row.id == s.as_str() || row.slug.as_deref() == Some(s.as_str()))
                .count()
                > 1
        }) {
            return Err(refused);
        }
        let selected: Vec<_> = self
            .resolve_service_rows(token, &rows, services)
            .await?
            .into_iter()
            .map(|entry| entry.row.id.clone())
            .collect();
        if selected.len() != services.len() {
            return Err(refused);
        }
        let person = ResourceOwner::Person {
            subject: owner.clone(),
        };
        let plan = self.scope_plan(token, &selected, &person).await?;
        // The approval proof has already validated the provider key ID.
        let response = self
            .http
            .get(format!("{}{KEYS_PATH}/{key}", self.base_url))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| KeyIssuerError::Unavailable("key authority unavailable".into()))?;
        let detail: ApprovalKey = read_json(response).await.map_err(|error| match error {
            ProviderReadError::Refused(status) => KeyIssuerError::Refused(status),
            _ => KeyIssuerError::Unavailable("key authority unavailable".into()),
        })?;
        if !detail.current(key) {
            return Err(refused);
        }
        // Resolution preserves request order. Reject aliases collapsed to a
        // single connection above so each service maps to exactly one ID.
        if requested.iter().any(|slug| {
            services
                .iter()
                .position(|s| s.as_str() == slug)
                .is_none_or(|i| !detail.covers(&plan, &selected[i]))
        }) {
            return Err(refused);
        }
        let mut connections = rows.iter().filter(|row| {
            row.is_active == Some(true) && row.catalog_service_id.as_deref() == Some(cma)
        });
        let connection = &connections
            .next()
            .ok_or(KeyIssuerError::UnexpectedAuthority)?
            .id;
        if connections.next().is_some() {
            return Err(refused);
        }
        let route;
        let cma_plan = if selected.contains(connection) {
            &plan
        } else {
            route = self
                .scope_plan(token, std::slice::from_ref(connection), &person)
                .await?;
            &route
        };
        if !detail.covers(cma_plan, connection) {
            return Err(refused);
        }
        Ok(())
    }
}
