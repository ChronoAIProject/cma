//! Fresh membership checks for one subscriber. The caller's original resource
//! fence is checked against the later cohort snapshot before any data release.
use cma_types::{
    resource_access::{
        AccessError, AccessPurpose, MembershipError, ResourceCapability, ResourceOwner,
        ResourceScope, ResourceShare,
    },
    Authorization, SubjectId,
};
use std::{collections::BTreeSet, time::SystemTime};

use crate::{rules, AccessDecision, CallerContext, OrganizationAuthority};

/// Inputs from one held stream authorization. The scope is read only after
/// the held decision and caller pass their opening checks.
pub struct HeldObservation<'a, S> {
    pub decision: &'a AccessDecision,
    pub binding: bool,
    pub scope: S,
    pub shares: &'a [ResourceShare],
}

// formal: blocked — Refresh only this subscriber's membership while keeping the original authority fence. | stream membership | OrganizationAuthority::organization_context is an async trait call. BTreeSet and SystemTime supply ordered recipients and live clocks. provider_membership and refreshed_membership prove custody and refusal priority. | membership_reads::stream_keeps_live_independent_authority_and_refuses_foreign_evidence
pub async fn observation_memberships<E: From<AccessError> + From<MembershipError>>(
    organizations: &dyn OrganizationAuthority,
    held: HeldObservation<'_, impl FnOnce() -> Result<ResourceScope, E>>,
    context: &CallerContext,
    credential: Option<&str>,
) -> Result<(), E> {
    let HeldObservation {
        decision: held,
        binding,
        scope,
        shares,
    } = held;
    let capability = ResourceCapability::ViewHistory;
    held.require(capability)?;
    if binding {
        return Ok(());
    }
    if !context.validate_principal() {
        return Err(AccessError::NotFound.into());
    }
    let scope = scope()?;
    let mut current = context.clone();
    current.memberships.clear();
    if AccessDecision::evaluate(
        &current,
        &scope,
        shares,
        AccessPurpose::Read,
        SystemTime::now(),
    )?
    .allows(capability)
    {
        return Ok(());
    }
    let recipients: BTreeSet<_> = shares
        .iter()
        .filter_map(
            |share| match rules::recipient_for_share(share, &context.caller.subject) {
                rules::ShareRecipient::Organization(organization) => Some(organization.clone()),
                rules::ShareRecipient::Link { organization } => organization.cloned(),
                rules::ShareRecipient::Unaccepted => None,
            },
        )
        .chain(match &scope.owner {
            ResourceOwner::Organization { subject } => Some(subject.clone()),
            _ => None,
        })
        .collect();
    let credential = credential.ok_or(MembershipError::Unavailable)?;
    let mut unavailable = false;
    for organization in recipients {
        match organizations
            .organization_context(
                &context.caller,
                credential,
                &SubjectId::new(organization.to_string()),
            )
            .await
        {
            Ok(evidence)
                if rules::provider_membership(
                    evidence.validate_principal(),
                    &context.credential,
                    &evidence.credential,
                    &context.caller.subject,
                    &evidence.caller.subject,
                    &organization,
                    &evidence
                        .memberships
                        .iter()
                        .map(|membership| &membership.organization)
                        .collect::<Vec<_>>(),
                ) =>
            {
                let provider_grants: Vec<_> = evidence.caller.authorization.iter().collect();
                current.caller.authorization =
                    Authorization::new(current.caller.authorization.iter().filter(|capability| {
                        rules::provider_has_grant(&provider_grants, *capability)
                    }));
                current.memberships.extend(evidence.memberships);
            }
            Err(MembershipError::NotMember) => {}
            _ => unavailable = true,
        }
    }
    let decision = AccessDecision::evaluate(
        &current,
        &scope,
        shares,
        AccessPurpose::Read,
        SystemTime::now(),
    )?;
    rules::refreshed_membership(decision.require(capability), unavailable).map_err(
        |error| -> E {
            match error {
                rules::RefreshRefusal::ProviderUnavailable => MembershipError::Unavailable.into(),
                rules::RefreshRefusal::Access(error) => error.into(),
            }
        },
    )?;
    // New membership evidence may narrow this release. It cannot extend the
    // original stream's lifetime or become another subscriber's decision.
    held.require(capability)?;
    Ok(())
}
