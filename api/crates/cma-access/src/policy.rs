use std::collections::BTreeSet;
use std::time::SystemTime;

use cma_types::resource_access::{
    AccessError, AccessPurpose, OrganizationRole, ResourceCapability, ResourceOwner, ResourceScope,
    ResourceSelector, ResourceShare, ShareMode, SharingIsolation,
};
use cma_types::{Caller, Capability, SubjectId};

use crate::{
    rules::{self, CapabilityResult, OrganizationShareGrant},
    CallerContext,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessDecision {
    capabilities: BTreeSet<ResourceCapability>,
    independent: BTreeSet<ResourceCapability>,
    deadline: Option<tokio::time::Instant>,
    /// A stream/ticket must revalidate by this deadline. Independent owner or
    /// operator capabilities remain usable through independent authority.
    pub revalidate_at: Option<SystemTime>,
    pub share_revisions: Vec<(String, u64)>,
    observations: Vec<super::ResourceAuthorityObservation>,
    /// Issued for a Guild launch grant rather than to the owner in person.
    guild_launch: bool,
}

impl AccessDecision {
    /// Monotonic lifetime for this capability; independent authority has no
    /// organization deadline. A stream must stop or obtain new evidence by it.
    // formal: blocked — Return a lifetime bound only for nonindependent grants. | resource grants | BTreeSet::contains supplies independent coverage and tokio::time::Instant is the retained deadline. The exact optional deadline result is open. | authorization::held_decisions_expire_without_removing_independent_operator_reads
    pub fn revalidation_deadline(
        &self,
        capability: ResourceCapability,
    ) -> Option<tokio::time::Instant> {
        if self.independent.contains(&capability) {
            None
        } else {
            self.deadline
        }
    }

    // formal: core — Inspect the granted sets and deadline for the requested capability. | rules::allows_capability
    pub fn allows(&self, capability: ResourceCapability) -> bool {
        let independent = self.independent.contains(&capability);
        let present = self.capabilities.contains(&capability);
        let before_deadline = independent
            || !present
            || self
                .deadline
                .is_none_or(|deadline| tokio::time::Instant::now() < deadline);
        rules::allows_capability(independent, present, before_deadline)
    }

    // formal: core — Preserve expiration, hidden-resource and forbidden refusal priority. | rules::require_capability
    pub fn require(&self, capability: ResourceCapability) -> Result<(), AccessError> {
        match rules::require_capability(
            self.allows(capability),
            self.capabilities.contains(&capability),
            !self.capabilities.is_empty(),
        ) {
            CapabilityResult::Granted => Ok(()),
            CapabilityResult::Revalidate => Err(AccessError::RevalidationRequired),
            CapabilityResult::Hidden => Err(AccessError::NotFound),
            CapabilityResult::Forbidden => Err(AccessError::Forbidden),
        }
    }

    // formal: blocked — Enumerate exactly the currently usable capabilities. | resource grants | BTreeSet::iter supplies the candidate capabilities. AccessDecision::allows uses the proved allows_capability rule for each candidate and reads tokio::time::Instant::now for expiring grants. | authorization::held_decisions_expire_without_removing_independent_operator_reads
    pub fn capabilities(&self) -> impl Iterator<Item = ResourceCapability> + '_ {
        self.capabilities
            .iter()
            .copied()
            .filter(|capability| self.allows(*capability))
    }

    /// The caller must read current ownership, shares and isolation from the
    /// resource policy store for each decision. Historical audit is not a store.
    // formal: blocked — Restrict a request-bound credential to live details and history grants. | resource grants | BTreeSet::retain filters the grants and SystemTime and tokio::time::Instant supply expiry. short_read_allowed proves read eligibility. Exact retained capabilities and the deadline cap are open. | request_read::short_read_authority_never_inherits_owner_write_capabilities_or_unbounded_lifetime
    pub fn evaluate(
        context: &CallerContext,
        scope: &ResourceScope,
        shares: &[ResourceShare],
        purpose: AccessPurpose,
        now: SystemTime,
    ) -> Result<Self, AccessError> {
        let super::CredentialSource::RequestBoundRead { expires_at } = context.credential_source
        else {
            return Self::evaluate_authority(context, scope, shares, purpose, now);
        };
        if !rules::short_read_allowed(matches!(purpose, AccessPurpose::Read), expires_at > now) {
            return Ok(Self::empty());
        }
        let mut result = Self::evaluate_authority(context, scope, shares, purpose, now)?;
        result.capabilities.retain(|capability| {
            matches!(
                capability,
                ResourceCapability::ViewDetails | ResourceCapability::ViewHistory
            )
        });
        result.independent.clear();
        if let Some(deadline) = context.credential_deadline() {
            result.deadline = Some(result.deadline.map_or(deadline, |old| old.min(deadline)));
        }
        result.revalidate_at = Some(
            result
                .revalidate_at
                .map_or(expires_at, |old| old.min(expires_at)),
        );
        Ok(result)
    }

    // formal: blocked — Grant owner, operator and currently usable organization and share rights. | resource grants | BTreeSet, share iterators, SystemTime and tokio::time::Instant supply grant and clock facts. The owner, organization-share and stale-evidence cores are proved. Exact grant accumulation and evidence selection are open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    fn evaluate_authority(
        context: &CallerContext,
        scope: &ResourceScope,
        shares: &[ResourceShare],
        purpose: AccessPurpose,
        now: SystemTime,
    ) -> Result<Self, AccessError> {
        let mut result = Self::empty();
        if !context.validate_principal() {
            return Ok(result);
        }
        let authority = &context.caller.authorization;
        if let ResourceOwner::Person { subject } = &scope.owner {
            if rules::grants_personal_owner(
                subject == &context.caller.subject,
                authority.allows(Capability::UseOwnSandboxes),
            ) {
                result.grant_owner();
                result.independent = result.capabilities.clone();
                result.observe_independent(super::ResourceAuthorizationBasis::PersonalOwner);
                return Ok(result);
            }
        }
        // Global operator authority remains explicit and grants no sharing,
        // bridge-management, profile-authoring or credential custody privileges.
        if authority.allows(Capability::ReadAllSandboxes) {
            result.grant_view(true);
        }
        if authority.allows(Capability::ControlAnySandbox) {
            result.grant_view(true);
            result.grant_interaction();
            result
                .capabilities
                .insert(ResourceCapability::ManageSandbox);
        }
        result.independent = result.capabilities.clone();
        result.observe_independent(super::ResourceAuthorizationBasis::GlobalOperator);
        if !authority.allows(Capability::UseOwnSandboxes) {
            return Ok(result);
        }
        let mut needs_revalidation = false;
        if let ResourceOwner::Organization { subject } = &scope.owner {
            if let Some(evidence) = match membership(context, subject, purpose, now) {
                Ok(evidence) => evidence,
                Err(_) => {
                    needs_revalidation = true;
                    None
                }
            } {
                let mut granted = Self::empty();
                granted.grant_view(true);
                if evidence.role == OrganizationRole::Admin {
                    granted.grant_owner();
                }
                result.observe_membership(evidence, granted, None);
            }
        }
        for share in shares.iter().filter(|share| {
            share.validate()
                && share.owner == scope.owner
                && share.revoked_at.is_none()
                && share.selector.covers(scope)
        }) {
            if let Some(link) = &share.link {
                if !link.accepted_subjects.contains(&context.caller.subject) {
                    continue;
                }
                let mut granted = Self::empty();
                // Explicit Agent-link consent covers the shared home but never
                // the parent Sandbox's lifecycle or the owner's credentials.
                granted.grant_view(true);
                if share.mode == ShareMode::ViewWrite {
                    granted.grant_interaction();
                }
                if let Some(organization) = link.audience.organization() {
                    let evidence = match membership(context, organization, purpose, now) {
                        Ok(Some(evidence)) => evidence,
                        Ok(None) => continue,
                        Err(_) => {
                            needs_revalidation = true;
                            continue;
                        }
                    };
                    result.observe_membership(evidence, granted, Some(share));
                } else {
                    result.capabilities.extend(&granted.capabilities);
                    result.observe(
                        now + std::time::Duration::from_secs(30),
                        tokio::time::Instant::now() + std::time::Duration::from_secs(30),
                    );
                    result
                        .observations
                        .push(super::ResourceAuthorityObservation {
                            capabilities: granted.capabilities.iter().copied().collect(),
                            basis: super::ResourceAuthorizationBasis::ShareRecipient {
                                subject: context.caller.subject.clone(),
                                share: super::ResourceGrantObservation {
                                    id: share.id.clone(),
                                    revision: share.revision,
                                    mode: share.mode,
                                    selector: share.selector.clone(),
                                },
                            },
                        });
                }
                result
                    .share_revisions
                    .push((share.id.clone(), share.revision));
                continue;
            }
            let evidence = match membership(context, &share.target_org_id, purpose, now) {
                Ok(Some(evidence)) => evidence,
                Ok(None) => continue,
                Err(_) => {
                    needs_revalidation = true;
                    continue;
                }
            };
            let whole_sandbox = matches!(share.selector, ResourceSelector::Sandbox { .. });
            let mut granted = Self::empty();
            granted.grant_view(whole_sandbox);
            let role_share = share.mode == ShareMode::OrgRoles;
            let admin = evidence.role == OrganizationRole::Admin;
            let isolated = scope.sharing_isolation == SharingIsolation::IndependentlyIsolated;
            let compatible_sandbox = role_share
                && admin
                && !whole_sandbox
                && !isolated
                && shares.iter().any(|other| {
                    other.validate()
                        && other.owner == scope.owner
                        && other.target_org_id == share.target_org_id
                        && other.mode == ShareMode::OrgRoles
                        && other.revoked_at.is_none()
                        && matches!(&other.selector, ResourceSelector::Sandbox { sandbox_id }
                            if sandbox_id == &scope.sandbox_id)
                });
            // An unsafe narrow grant never gains interaction, even if a
            // historical creation check ran before the Sandbox changed.
            match rules::organization_share(
                role_share,
                admin,
                whole_sandbox,
                isolated,
                compatible_sandbox,
            ) {
                OrganizationShareGrant::ViewOnly => {}
                OrganizationShareGrant::AgentInteraction => granted.grant_interaction(),
                OrganizationShareGrant::SandboxManagement => {
                    granted.grant_interaction();
                    granted
                        .capabilities
                        .insert(ResourceCapability::ManageSandbox);
                }
            }
            result.observe_membership(evidence, granted, Some(share));
            result
                .share_revisions
                .push((share.id.clone(), share.revision));
        }
        if rules::needs_revalidation(!result.capabilities.is_empty(), needs_revalidation) {
            return Err(AccessError::RevalidationRequired);
        }
        Ok(result)
    }

    /// Retained owner-only boundaries use the same personal policy while their
    /// organization/share projections are introduced. No subject-kind inference.
    // formal: blocked — Return the exact independent owner privileges and audit. | resource grants | BTreeSet stores the grants and Authorization::allows supplies the caller's authority. grants_personal_owner proves the owner gate. Exact owner grant contents and audit attribution are open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    pub fn personal(caller: &Caller, owner: &SubjectId) -> Self {
        let mut result = Self::empty();
        if rules::grants_personal_owner(
            &caller.subject == owner,
            caller.authorization.allows(Capability::UseOwnSandboxes),
        ) {
            result.grant_owner();
            result.independent = result.capabilities.clone();
            result.observe_independent(super::ResourceAuthorizationBasis::PersonalOwner);
        }
        result
    }

    // formal: blocked — Give the binding only its permitted Agent or parent capabilities. | resource grants | BTreeSet::extend stores the capabilities and String::to_owned copies the binding ID. The exact grant list for each branch and audit attribution are open. | binding::binding_lineage_checks_every_parent_and_both_owner_identities
    pub fn binding(binding_id: &str, generation: u64, revive_parent: bool) -> Self {
        let mut result = Self::empty();
        result.capabilities.extend(if revive_parent {
            vec![ResourceCapability::ManageSandbox]
        } else {
            vec![
                ResourceCapability::ViewDetails,
                ResourceCapability::ViewHistory,
                ResourceCapability::Interact,
                ResourceCapability::OperateAgent,
            ]
        });
        result.independent = result.capabilities.clone();
        result.observe_independent(super::ResourceAuthorizationBasis::ExternalBinding {
            binding_id: binding_id.to_owned(),
            generation,
        });
        result
    }

    /// What an owner's Guild launch grant carries, one capability at a
    /// time: a message to the owner's own Agent, waking that Agent's
    /// Sandbox for it, or interrupting the turn it began. It is the owner's
    /// authority, handed on for this alone; no approval, steering, view or
    /// other management comes with it.
    // formal: blocked — Attach the requested already-authorized capability to an owner launch. | resource grants | BTreeSet::insert and BTreeSet::clone store the granted capability. Exact correspondence between that input and the launch observation is open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    pub fn guild_launch(capability: ResourceCapability) -> Self {
        let mut result = Self::empty();
        result.capabilities.insert(capability);
        result.independent = result.capabilities.clone();
        result.observe_independent(super::ResourceAuthorizationBasis::PersonalOwner);
        result.guild_launch = true;
        result
    }

    // formal: no decision — Return the stored launch attribution flag.
    pub fn is_guild_launch(&self) -> bool {
        self.guild_launch
    }

    // formal: no decision — Initialize all decision data to absent and its sets to empty.
    fn empty() -> Self {
        Self {
            capabilities: BTreeSet::new(),
            independent: BTreeSet::new(),
            deadline: None,
            revalidate_at: None,
            share_revisions: Vec::new(),
            observations: Vec::new(),
            guild_launch: false,
        }
    }

    // formal: no decision — Borrow the retained observations in their recorded order.
    pub fn audit_observations(&self) -> &[super::ResourceAuthorityObservation] {
        &self.observations
    }

    // formal: blocked — Add an observation only for a nonempty set of independent rights. | resource grants | BTreeSet::is_empty and BTreeSet::iter supply independent grants. The conditional observation insertion and exact capability sequence are open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    fn observe_independent(&mut self, basis: super::ResourceAuthorizationBasis) {
        if !self.independent.is_empty() {
            self.observations.push(super::ResourceAuthorityObservation {
                capabilities: self.independent.iter().copied().collect(),
                basis,
            });
        }
    }

    // formal: blocked — Record the bounded membership lifetime and the exact granted rights. | resource grants | BTreeSet::extend supplies the grant union, RFC 3339 formatting supplies stored time, and tokio::time::Instant supplies expiry. The exact observation fields, grant union and deadline updates are open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    fn observe_membership(
        &mut self,
        evidence: &super::OrganizationMembership,
        granted: Self,
        share: Option<&ResourceShare>,
    ) {
        self.capabilities.extend(&granted.capabilities);
        self.observe(evidence.expires_at, evidence.monotonic_deadline());
        self.observations.push(super::ResourceAuthorityObservation {
            capabilities: granted.capabilities.into_iter().collect(),
            basis: super::ResourceAuthorizationBasis::Organization {
                issuer: evidence.credential.issuer.clone(),
                organization: evidence.organization.clone(),
                role: evidence.role,
                observed_at: cma_types::rfc3339_at(evidence.observed_at),
                expires_at: cma_types::rfc3339_at(evidence.expires_at),
                share: share.map(|share| super::ResourceGrantObservation {
                    id: share.id.clone(),
                    revision: share.revision,
                    mode: share.mode,
                    selector: share.selector.clone(),
                }),
            },
        });
    }

    // formal: blocked — Retain the earliest wall and monotonic revocation deadlines. | resource grants | SystemTime::min and tokio::time::Instant::min compare the retained and supplied deadlines. Selection of the earlier deadline in both fields is open. | authorization::held_decisions_expire_without_removing_independent_operator_reads
    fn observe(&mut self, expires: SystemTime, deadline: tokio::time::Instant) {
        self.revalidate_at = Some(self.revalidate_at.map_or(expires, |old| old.min(expires)));
        self.deadline = Some(self.deadline.map_or(deadline, |old| old.min(deadline)));
    }

    // formal: blocked — Give detail, history and artifact reads and the authorized file access. | resource grants | BTreeSet::extend and BTreeSet::insert store the requested view grants. The exact read set and conditional file grant are open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    fn grant_view(&mut self, files: bool) {
        self.capabilities.extend([
            ResourceCapability::ViewDetails,
            ResourceCapability::ViewHistory,
            ResourceCapability::ViewArtifacts,
        ]);
        if files {
            self.capabilities.insert(ResourceCapability::ViewFiles);
        }
    }

    // formal: blocked — Give the exact interaction and approval capabilities. | resource grants | BTreeSet::extend stores the interaction grants. The exact grant set is open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    fn grant_interaction(&mut self) {
        self.capabilities.extend([
            ResourceCapability::Interact,
            ResourceCapability::ResolveApproval,
            ResourceCapability::OperateAgent,
        ]);
    }

    // formal: blocked — Give the total set of owner capabilities. | resource grants | BTreeSet::extend and the view and interaction methods store the owner grants. The exact combined grant set is open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    fn grant_owner(&mut self) {
        self.grant_view(true);
        self.grant_interaction();
        self.capabilities.extend([
            ResourceCapability::ManageSandbox,
            ResourceCapability::ManageBridge,
            ResourceCapability::ManageSharing,
        ]);
    }
}

// formal: blocked — Require unique current evidence for the organization, also checking mutation start time. | resource grants | Iterator::filter supplies matches by organization and credential, and SystemTime supplies mutation freshness. membership_usable proves acceptance for the projected facts. Exact match selection and the mutation-time comparisons are open. | authorization::held_decisions_expire_without_removing_independent_operator_reads
fn membership<'a>(
    context: &'a CallerContext,
    organization: &SubjectId,
    purpose: AccessPurpose,
    now: SystemTime,
) -> Result<Option<&'a super::OrganizationMembership>, AccessError> {
    let mut matches = context.memberships.iter().filter(|evidence| {
        &evidence.organization == organization && evidence.credential == context.credential
    });
    let Some(evidence) = matches.next() else {
        return Ok(None);
    };
    let single = matches.next().is_none();
    let current = single && evidence.is_current(&context.credential, now);
    let observed_in_operation = !matches!(purpose, AccessPurpose::Mutation { started_at }
        if started_at > now || evidence.observed_at < started_at);
    if !rules::membership_usable(single, current, observed_in_operation) {
        return Err(AccessError::RevalidationRequired);
    }
    Ok(Some(evidence))
}
