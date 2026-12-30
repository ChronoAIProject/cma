use serde::{Serialize, Serializer};

use cma_types::{
    resource_access::{MembershipError, OrganizationRole},
    Caller, SubjectId,
};

use crate::CallerContext;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrganizationChoice {
    pub id: SubjectId,
    pub role: OrganizationRole,
    pub display_name: Option<String>,
}

#[derive(Serialize)]
#[serde(rename = "OrganizationRole", rename_all = "snake_case")]
enum OrganizationRoleWire {
    Admin,
    Member,
    Viewer,
}

#[derive(Serialize)]
#[serde(rename = "OrganizationChoice")]
struct OrganizationChoiceWire<'a> {
    id: &'a str,
    role: OrganizationRoleWire,
    display_name: Option<&'a str>,
}

impl Serialize for OrganizationChoice {
    // formal: blocked — Preserve the organization choice wire fields. | Serde | The borrowed values and the corresponding unit role variant are passed to Serde's generated serializer. | membership_reads::organization_choices_preserve_the_wire_fields
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        OrganizationChoiceWire {
            id: self.id.as_str(),
            role: match self.role {
                OrganizationRole::Admin => OrganizationRoleWire::Admin,
                OrganizationRole::Member => OrganizationRoleWire::Member,
                OrganizationRole::Viewer => OrganizationRoleWire::Viewer,
            },
            display_name: self.display_name.as_deref(),
        }
        .serialize(serializer)
    }
}

/// Request-bound identity provider port. Credentials are supplied only by the
/// authenticated boundary/custody adapter and never stored in these results.
#[async_trait::async_trait]
pub trait OrganizationAuthority: Send + Sync {
    async fn organization_context(
        &self,
        caller: &Caller,
        credential: &str,
        organization: &SubjectId,
    ) -> Result<CallerContext, MembershipError>;

    /// Presentation inventory is not reusable membership evidence.
    async fn organization_choices(
        &self,
        caller: &Caller,
        credential: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError>;
}
