//! Current organization evidence shared by resource inventory readers.
use cma_types::{resource_access::MembershipError, Authorization, SubjectId};
use futures_util::{stream, StreamExt, TryStreamExt};

use crate::{rules, CallerContext, OrganizationChoice};

/// The owning service supplies current, independently validated organization
/// evidence and performs the final freshness check against the same capability.
#[async_trait::async_trait]
pub trait InventoryMembershipSource: Sync {
    type Error: From<MembershipError> + Send;

    async fn organization_choices(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
    ) -> Result<Vec<OrganizationChoice>, Self::Error>;

    async fn inventory_context(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        organization: &SubjectId,
    ) -> Result<CallerContext, Self::Error>;

    fn is_not_member(error: &Self::Error) -> bool;

    fn require_inventory_membership(
        &self,
        context: &CallerContext,
        organization: &SubjectId,
    ) -> Result<(), Self::Error>;
}

pub struct InventoryMemberships {
    pub context: CallerContext,
    organizations: Vec<(SubjectId, CallerContext)>,
}
impl InventoryMemberships {
    // formal: blocked — Load bounded current memberships and intersect their authority in request order. | inventory membership | InventoryMembershipSource async trait calls and futures_util::StreamExt::buffered carry provider effects. inventory_fanout, inventory_subject and inventory_choice prove discovery and refusal rules. providers_allow proves the intersection over each candidate capability. | membership_reads::inventory_bounds_discovery_and_keeps_explicit_refusals
    pub async fn load<S: InventoryMembershipSource>(
        access: &S,
        context: &CallerContext,
        credential: Option<&str>,
        organization: Option<&SubjectId>,
    ) -> Result<Self, S::Error> {
        let ids = if let Some(id) = organization {
            vec![id.clone()]
        } else {
            let choices = access.organization_choices(context, credential).await?;
            // Bound discovery fanout and memory independently of Agent page size.
            if !rules::inventory_fanout(choices.len()) {
                return Err(MembershipError::Unavailable.into());
            }
            choices.into_iter().map(|choice| choice.id).collect()
        };
        if ids.iter().any(|id| {
            let text = id.as_str();
            !rules::inventory_subject(text.len(), text.trim() == text)
        }) {
            return Err(MembershipError::InvalidEvidence.into());
        }
        let organizations: Vec<_> = stream::iter(ids.into_iter().map(|id| async move {
            let result = access.inventory_context(context, credential, &id).await;
            let not_member = result.as_ref().err().is_some_and(S::is_not_member);
            rules::inventory_choice(
                result.map(|current| (id, current)),
                organization.is_none(),
                not_member,
            )
        }))
        .buffered(8)
        .try_collect::<Vec<_>>()
        .await?
        .into_iter()
        .flatten()
        .collect();
        let mut current = context.clone();
        current.memberships.clear();
        current.caller.authorization =
            Authorization::new(context.caller.authorization.iter().filter(|capability| {
                rules::providers_allow(organizations.len(), |index| {
                    organizations[index]
                        .1
                        .caller
                        .authorization
                        .allows(*capability)
                })
            }));
        for (_, evidence) in &organizations {
            current
                .memberships
                .extend(evidence.memberships.iter().cloned());
        }
        let value = Self {
            context: current,
            organizations,
        };
        value.require(access)?;
        Ok(value)
    }
    // formal: blocked — Return the retained organization identifiers in discovery order. | inventory projection | Vec iteration and SubjectId::clone carry the ordered lookup results into the requested identifiers. | membership_reads::inventory_exposes_only_the_intersection_of_fresh_authority
    pub fn ids(&self) -> Vec<SubjectId> {
        self.organizations
            .iter()
            .map(|(id, _)| id.clone())
            .collect()
    }
    // formal: blocked — Require the same retained membership for each organization in order. | inventory port | InventoryMembershipSource::require_inventory_membership implements the clock and authority check. The first error short-circuits the ordered Vec iteration. | membership_reads::inventory_exposes_only_the_intersection_of_fresh_authority
    pub fn require<S: InventoryMembershipSource>(&self, access: &S) -> Result<(), S::Error> {
        for (id, context) in &self.organizations {
            access.require_inventory_membership(context, id)?;
        }
        Ok(())
    }
}
