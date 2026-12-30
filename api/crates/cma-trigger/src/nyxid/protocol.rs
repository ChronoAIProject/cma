use cma_types::{rfc3339_at, seconds_from_rfc3339, ServiceId};
use layer2_core::trigger_domain::ServiceRequirementState;
use serde::{Deserialize, Serialize};
use url::Url;

use super::{ServiceConnectionError, PROVIDER_MALFORMED};
use crate::rules::{
    nyxid_connected_service_valid, nyxid_has_catalog_slug, nyxid_listing_requirement_state,
    nyxid_matching_service_indices, nyxid_row_requirement_state, nyxid_select_catalog_service,
    nyxid_select_service, nyxid_service_rank, nyxid_source_allowed, nyxid_timestamp_usable,
    nyxid_user_service_rows_allowed, nyxid_valid_browser_origin, nyxid_valid_connect_segments,
    nyxid_valid_provider_id, NyxidBrowserOrigin, NyxidCredentialSource, NyxidRequirement,
    NyxidServiceRowView, NyxidServiceSelection,
};

#[derive(Serialize)]
pub struct CreateConnectLinkRequest<'a> {
    pub service_slug: &'a str,
    pub expires_in: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_url: Option<String>,
}

#[derive(Deserialize)]
pub struct CreateConnectLinkResponse {
    pub id: String,
    pub connect_url: String,
    pub expires_at: String,
}

#[derive(Deserialize)]
pub struct ConnectLinkResponse {
    pub id: String,
    pub status: ConnectLinkStatus,
    pub service_slug: String,
    pub expires_at: String,
    #[serde(default)]
    pub connected_service: Option<ConnectedService>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectLinkStatus {
    Pending,
    Completed,
    Expired,
    Cancelled,
}

#[derive(Deserialize)]
pub struct ConnectedService {
    pub id: String,
    pub slug: String,
}

impl ConnectedService {
    pub fn is_valid(&self) -> bool {
        let id: Vec<_> = self.id.chars().take(257).collect();
        let slug: Vec<_> = self.slug.chars().collect();
        nyxid_connected_service_valid(&id, self.id.len(), &slug)
    }
}

#[derive(Deserialize)]
pub struct UserServiceRow {
    pub id: String,
    pub slug: String,
    #[serde(default)]
    pub catalog_service_id: Option<String>,
    #[serde(default)]
    pub catalog_service_slug: Option<String>,
    #[serde(default)]
    pub is_active: Option<bool>,
    #[serde(default)]
    pub credential_source: Option<UserServiceCredentialSource>,
}

impl UserServiceRow {
    pub fn has_catalog_slug(&self, service: &ServiceId) -> bool {
        nyxid_has_catalog_slug(
            self.catalog_service_id.is_some(),
            self.catalog_service_slug.as_deref(),
            service.as_str(),
        )
    }

    pub fn is_allowed(&self) -> bool {
        nyxid_source_allowed(credential_source(self.credential_source.as_ref()))
    }

    pub fn is_usable(&self) -> bool {
        nyxid_row_requirement_state(
            credential_source(self.credential_source.as_ref()),
            self.is_active,
        ) == NyxidRequirement::Satisfied
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UserServiceCredentialSource {
    Personal,
    Org { allowed: bool },
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum UserServiceListing {
    Bare(Vec<UserServiceRow>),
    Wrapped {
        #[serde(alias = "items", alias = "user_services")]
        services: Vec<UserServiceRow>,
    },
}

impl UserServiceListing {
    fn into_rows(self) -> Vec<UserServiceRow> {
        match self {
            Self::Bare(rows) => rows,
            Self::Wrapped { services } => services,
        }
    }
}

pub fn bounded_user_services(
    listing: UserServiceListing,
) -> Result<Vec<UserServiceRow>, ServiceConnectionError> {
    let rows = listing.into_rows();
    if !nyxid_user_service_rows_allowed(rows.len()) {
        return Err(malformed());
    }
    Ok(rows)
}

pub(super) fn credential_source(
    source: Option<&UserServiceCredentialSource>,
) -> NyxidCredentialSource {
    match source {
        Some(UserServiceCredentialSource::Personal) => NyxidCredentialSource::Personal,
        Some(UserServiceCredentialSource::Org { allowed: true }) => {
            NyxidCredentialSource::OrganizationAllowed
        }
        Some(UserServiceCredentialSource::Org { allowed: false }) => {
            NyxidCredentialSource::OrganizationDenied
        }
        None => NyxidCredentialSource::Unspecified,
    }
}

fn service_row_rank(row: &UserServiceRow) -> u8 {
    nyxid_service_rank(
        credential_source(row.credential_source.as_ref()),
        row.is_active == Some(true),
    )
}

pub fn matching_services<'a>(
    service: &ServiceId,
    rows: &'a [UserServiceRow],
) -> Vec<&'a UserServiceRow> {
    let observed: Vec<_> = rows
        .iter()
        .map(|row| (row.id.as_str(), row.slug.as_str()))
        .collect();
    nyxid_matching_service_indices(service.as_str(), &observed)
        .into_iter()
        .map(|index| &rows[index])
        .collect()
}

/// Select the user-service row that represents a slug request.
///
/// NyxID can legitimately expose both a personal and an organization row for
/// the same slug. Exact IDs remain strict: duplicate exact bindings are
/// rejected by returning `None`. Slug lookups use the same deterministic
/// preference everywhere in CMA so requirement checks, catalog metadata, and
/// credential probes cannot disagree about which binding is active.
pub fn selected_service<'a>(
    service: &ServiceId,
    rows: &'a [UserServiceRow],
) -> Option<&'a UserServiceRow> {
    match select(service, rows) {
        NyxidServiceSelection::Selected(index) => rows.get(index),
        _ => None,
    }
}

fn select(service: &ServiceId, rows: &[UserServiceRow]) -> NyxidServiceSelection {
    let observed: Vec<_> = rows
        .iter()
        .map(|row| NyxidServiceRowView {
            id: &row.id,
            slug: &row.slug,
            rank: service_row_rank(row),
        })
        .collect();
    nyxid_select_service(service.as_str(), &observed)
}

pub fn selected_catalog_service<'a>(
    catalog_id: &str,
    rows: &'a [UserServiceRow],
) -> Option<&'a UserServiceRow> {
    let observed: Vec<_> = rows
        .iter()
        .map(|row| row.catalog_service_id.as_deref())
        .collect();
    nyxid_select_catalog_service(catalog_id, &observed).and_then(|index| rows.get(index))
}

pub fn requirement_state(service: &ServiceId, rows: &[UserServiceRow]) -> ServiceRequirementState {
    observed_requirement(service, rows).0
}

// formal: blocked — Resolve the verified selection index to borrowed Serde row data through slice::get | nyxid_select_service and nyxid_listing_requirement_state | launch_requirements_probe_only_the_selected_usable_owner_row
pub(super) fn observed_requirement<'a>(
    service: &ServiceId,
    rows: &'a [UserServiceRow],
) -> (ServiceRequirementState, Option<&'a UserServiceRow>) {
    let selection = select(service, rows);
    let row = match selection {
        NyxidServiceSelection::Selected(index) => rows.get(index),
        _ => None,
    };
    let observed = row.map(UserServiceRow::observed_requirement);
    (
        requirement(nyxid_listing_requirement_state(selection, observed)),
        row,
    )
}

impl UserServiceRow {
    fn observed_requirement(&self) -> NyxidRequirement {
        nyxid_row_requirement_state(
            credential_source(self.credential_source.as_ref()),
            self.is_active,
        )
    }

    pub fn requirement_state(&self) -> ServiceRequirementState {
        requirement(self.observed_requirement())
    }
}

fn requirement(value: NyxidRequirement) -> ServiceRequirementState {
    match value {
        NyxidRequirement::Satisfied => ServiceRequirementState::Satisfied,
        NyxidRequirement::Inactive => ServiceRequirementState::Inactive,
        NyxidRequirement::Missing => ServiceRequirementState::Missing,
        NyxidRequirement::Unknown => ServiceRequirementState::Unknown,
    }
}

// formal: blocked — Parse and retain the exact browser origin | url::Url::parse and Origin::ascii_serialization | nyxid_valid_browser_origin verifies the complete plain-data guard | provider_origin_timestamp_and_connect_path_keep_exact_boundary
pub fn canonical_browser_origin(value: &str) -> Result<Url, ServiceConnectionError> {
    let origin = Url::parse(value).map_err(|_| malformed())?;
    let serialized = origin.origin().ascii_serialization();
    if !nyxid_valid_browser_origin(
        value,
        NyxidBrowserOrigin {
            scheme: origin.scheme(),
            has_host: origin.host_str().is_some(),
            username: origin.username(),
            has_password: origin.password().is_some(),
            path: origin.path(),
            has_query: origin.query().is_some(),
            has_fragment: origin.fragment().is_some(),
            serialized: &serialized,
        },
    ) {
        return Err(malformed());
    }
    Ok(origin)
}

// formal: blocked — Normalize the exact supplied provider timestamp | bson::DateTime and rfc3339_at | nyxid_timestamp_usable checks the epoch and the canonical rendering | provider_origin_timestamp_and_connect_path_keep_exact_boundary
pub fn canonical_provider_timestamp(value: &str) -> Result<String, ServiceConnectionError> {
    let timestamp = bson::DateTime::parse_rfc3339_str(value).map_err(|_| malformed())?;
    let millis = timestamp.timestamp_millis();
    if !nyxid_timestamp_usable(millis, true) {
        return Err(malformed());
    }
    let canonical = rfc3339_at(timestamp.to_system_time());
    if !nyxid_timestamp_usable(millis, seconds_from_rfc3339(&canonical).is_some()) {
        return Err(malformed());
    }
    Ok(canonical)
}

// formal: blocked — Obtain the exact path segments | url::Url::path_segments | nyxid_valid_connect_segments proves the segment and token grammar | provider_origin_timestamp_and_connect_path_keep_exact_boundary
pub fn valid_connect_path(url: &Url) -> bool {
    let Some(segments) = url.path_segments() else {
        return false;
    };
    let observed: Vec<_> = segments.take(3).map(str::as_bytes).collect();
    nyxid_valid_connect_segments(&observed)
}

pub fn valid_provider_id(value: &str) -> bool {
    let observed: Vec<_> = value.chars().take(257).collect();
    nyxid_valid_provider_id(&observed, value.len())
}

pub fn malformed() -> ServiceConnectionError {
    ServiceConnectionError::Malformed(PROVIDER_MALFORMED.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        id: &str,
        slug: &str,
        is_active: Option<bool>,
        credential_source: Option<UserServiceCredentialSource>,
    ) -> UserServiceRow {
        UserServiceRow {
            id: id.to_owned(),
            slug: slug.to_owned(),
            catalog_service_id: None,
            catalog_service_slug: None,
            is_active,
            credential_source,
        }
    }

    #[test]
    fn slug_prefers_active_personal_over_allowed_organization() {
        let rows = vec![
            row(
                "org-row",
                "chrono-llm-public",
                Some(true),
                Some(UserServiceCredentialSource::Org { allowed: true }),
            ),
            row(
                "personal-row",
                "chrono-llm-public",
                Some(true),
                Some(UserServiceCredentialSource::Personal),
            ),
        ];
        let service = ServiceId::new("chrono-llm-public");
        assert_eq!(
            selected_service(&service, &rows).map(|row| row.id.as_str()),
            Some("personal-row")
        );
        assert_eq!(
            requirement_state(&service, &rows),
            ServiceRequirementState::Satisfied
        );
    }

    #[test]
    fn slug_falls_back_to_allowed_organization_when_personal_is_unusable() {
        let rows = vec![
            row(
                "personal-row",
                "ornn-api",
                Some(false),
                Some(UserServiceCredentialSource::Personal),
            ),
            row(
                "org-row",
                "ornn-api",
                Some(true),
                Some(UserServiceCredentialSource::Org { allowed: true }),
            ),
        ];
        let service = ServiceId::new("ornn-api");
        assert_eq!(
            selected_service(&service, &rows).map(|row| row.id.as_str()),
            Some("org-row")
        );
        assert_eq!(
            requirement_state(&service, &rows),
            ServiceRequirementState::Satisfied
        );
    }

    #[test]
    fn denied_organization_is_never_preferred_over_personal() {
        let rows = vec![
            row(
                "denied-org",
                "ornn-api",
                Some(true),
                Some(UserServiceCredentialSource::Org { allowed: false }),
            ),
            row(
                "personal-row",
                "ornn-api",
                Some(true),
                Some(UserServiceCredentialSource::Personal),
            ),
        ];
        let service = ServiceId::new("ornn-api");
        assert_eq!(
            selected_service(&service, &rows).map(|row| row.id.as_str()),
            Some("personal-row")
        );
        assert_eq!(
            requirement_state(&service, &rows),
            ServiceRequirementState::Satisfied
        );
    }

    #[test]
    fn duplicate_exact_ids_remain_unknown() {
        let rows = vec![
            row("same-id", "first", Some(true), None),
            row("same-id", "second", Some(true), None),
        ];
        let service = ServiceId::new("same-id");
        assert!(selected_service(&service, &rows).is_none());
        assert_eq!(
            requirement_state(&service, &rows),
            ServiceRequirementState::Unknown
        );
    }

    #[test]
    fn same_rank_slug_rows_are_selected_by_id_for_stability() {
        let rows = vec![
            row(
                "z-org",
                "service",
                Some(true),
                Some(UserServiceCredentialSource::Org { allowed: true }),
            ),
            row(
                "a-org",
                "service",
                Some(true),
                Some(UserServiceCredentialSource::Org { allowed: true }),
            ),
        ];
        let service = ServiceId::new("service");
        assert_eq!(
            selected_service(&service, &rows).map(|row| row.id.as_str()),
            Some("a-org")
        );
    }
}
