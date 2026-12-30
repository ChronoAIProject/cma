//! Fresh membership checks for one subscriber. The caller's original resource
//! fence is checked against the later cohort snapshot before any data release.
use cma_types::{
    resource_access::{
        AccessError, AccessPurpose, MembershipError, ResourceCapability, ResourceScope,
        ResourceShare,
    },
    Authorization,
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

// formal: blocked — Refresh only this subscriber's membership while keeping the original authority fence. | stream membership | OrganizationAuthority::organization_context is an async trait call. BTreeSet orders recipients and SystemTime and Tokio Instant supply clocks. stream_recipients, stream_provider_evidence, provider_membership, inventory_grants, refreshed_membership and recheck_retained select recipients, bind evidence and retain the original authority. | membership_reads::stream_keeps_live_independent_authority_and_refuses_foreign_evidence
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
    let recipients: BTreeSet<_> =
        rules::stream_recipients(shares, &scope.owner, &context.caller.subject)
            .into_iter()
            .collect();
    let credential = credential.ok_or(MembershipError::Unavailable)?;
    let mut unavailable = false;
    let mut provider_grants = Vec::new();
    for organization in recipients {
        let evidence = organizations
            .organization_context(&context.caller, credential, organization)
            .await;
        let qualified = rules::stream_provider_evidence(evidence, |evidence| {
            rules::provider_membership(
                evidence.validate_principal(),
                &context.credential,
                &evidence.credential,
                &context.caller.subject,
                &evidence.caller.subject,
                organization,
                &evidence
                    .memberships
                    .iter()
                    .map(|membership| &membership.organization)
                    .collect::<Vec<_>>(),
            )
        });
        match qualified {
            Ok(Some(evidence)) => {
                provider_grants.push(evidence.caller.authorization.iter().collect());
                current.memberships.extend(evidence.memberships);
            }
            Ok(None) => {}
            Err(_) => unavailable = true,
        }
    }
    let requested: Vec<_> = context.caller.authorization.iter().collect();
    current.caller.authorization =
        Authorization::new(crate::inventory_rules::inventory_grants(&requested, &provider_grants));

    let decision = AccessDecision::evaluate(
        &current,
        &scope,
        shares,
        AccessPurpose::Read,
        SystemTime::now(),
    )?;
    let refreshed = rules::refreshed_membership(decision.require(capability), unavailable).map_err(
        |error| -> E {
            match error {
                rules::RefreshRefusal::ProviderUnavailable => MembershipError::Unavailable.into(),
                rules::RefreshRefusal::Access(error) => error.into(),
            }
        },
    );
    // New membership evidence may narrow this release. It cannot extend the
    // original stream's lifetime or become another subscriber's decision.
    rules::recheck_retained(refreshed, || held.require(capability).map_err(E::from))
}
