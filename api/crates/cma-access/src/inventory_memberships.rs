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
    // formal: blocked — Load bounded current memberships and intersect their authority in request order. | inventory membership | InventoryMembershipSource async trait calls and futures_util::StreamExt::buffered carry provider effects. inventory_needs_discovery and inventory_subjects prove source selection, fanout and validation of every chosen subject. inventory_choice preserves ordered provider refusals. inventory_grants proves the exact requested and provider intersection and require_inventory_pairs covers every retained pair. | membership_reads::inventory_bounds_discovery_and_keeps_explicit_refusals
    pub async fn load<S: InventoryMembershipSource>(
        access: &S,
        context: &CallerContext,
        credential: Option<&str>,
        organization: Option<&SubjectId>,
    ) -> Result<Self, S::Error> {
        let explicit = organization.map(SubjectId::as_str);
        let discovered = crate::inventory_rules::inventory_needs_discovery(explicit);
        let choices = if discovered {
            let choices = access.organization_choices(context, credential).await?;
            if !rules::inventory_fanout(choices.len()) {
                return Err(MembershipError::Unavailable.into());
            }
            choices
        } else {
            Vec::new()
        };
        let choices: Vec<_> = choices.iter().map(|choice| choice.id.as_str()).collect();
        let ids: Vec<_> = crate::inventory_rules::inventory_subjects(explicit, &choices)?
            .into_iter()
            .map(SubjectId::new)
            .collect();
        let organizations: Vec<_> = stream::iter(ids.into_iter().map(|id| async move {
            let result = access.inventory_context(context, credential, &id).await;
            let not_member = result.as_ref().err().is_some_and(S::is_not_member);
            rules::inventory_choice(result.map(|current| (id, current)), discovered, not_member)
        }))
        .buffered(8)
        .try_collect::<Vec<_>>()
        .await?
        .into_iter()
        .flatten()
        .collect();
        let mut current = context.clone();
        current.memberships.clear();
        let provider_grants: Vec<Vec<_>> = organizations
            .iter()
            .map(|(_, evidence)| evidence.caller.authorization.iter().collect())
            .collect();
        let requested: Vec<_> = context.caller.authorization.iter().collect();
        current.caller.authorization = Authorization::new(
            crate::inventory_rules::inventory_grants(&requested, &provider_grants),
        );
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
    // formal: core — Preserve every original organization ID in its retained order. | rules::inventory_ids
    pub fn ids(&self) -> Vec<SubjectId> {
        rules::inventory_ids(&self.organizations)
    }
    // formal: core — Pass the exact retained pairs to the proved ordered first-refusal loop and run the synchronous authority port on each selected pair. | inventory_rules::require_inventory_pairs
    pub fn require<S: InventoryMembershipSource>(&self, access: &S) -> Result<(), S::Error> {
        crate::inventory_rules::require_inventory_pairs(&self.organizations, |_, (id, context)| {
            access.require_inventory_membership(context, id)
        })
    }
}
