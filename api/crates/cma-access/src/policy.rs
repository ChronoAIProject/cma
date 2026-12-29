use std::collections::BTreeSet;
use std::time::SystemTime;

use cma_types::resource_access::{
    AccessError, AccessPurpose, OrganizationRole, ResourceCapability, ResourceOwner, ResourceScope,
    ResourceSelector, ResourceShare, ShareMode, SharingIsolation,
};
use cma_types::{Caller, Capability, SubjectId};

use crate::{
    rules::{self, AuthorityOpening, CapabilityGrant, CapabilityResult, ShareRecipient},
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
    const EMPTY: Self = Self {
        capabilities: BTreeSet::new(),
        independent: BTreeSet::new(),
        deadline: None,
        revalidate_at: None,
        share_revisions: Vec::new(),
        observations: Vec::new(),
        guild_launch: false,
    };

    /// Monotonic lifetime for this capability; independent authority has no
    /// organization deadline. A stream must stop or obtain new evidence by it.
    // formal: core — Project independent coverage from the capability set and retain the exact deadline for other grants. | rules::revalidation_deadline
    pub fn revalidation_deadline(
        &self,
        capability: ResourceCapability,
    ) -> Option<tokio::time::Instant> {
        rules::revalidation_deadline(self.independent.contains(&capability), self.deadline)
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
    // formal: blocked — Restrict a request-bound credential to live details and history grants. | resource grants | short_read_allowed checks eligibility, retain_short_read proves the exact grant intersection and earliest_deadline selects the clock bounds. The SystemTime and Tokio Instant projection and cma-types credential variant extraction remain open. | request_read::short_read_authority_never_inherits_owner_write_capabilities_or_unbounded_lifetime
    pub fn evaluate(
        context: &CallerContext,
        scope: &ResourceScope,
        shares: &[ResourceShare],
        purpose: AccessPurpose,
        now: SystemTime,
    ) -> Result<Self, AccessError> {
        let super::CredentialSource::RequestBoundRead { expires_at } = context.credential_source
        else {
            return Self::evaluate_authority(context, scope, shares, purpose, now)
                .map(|(result, _)| result);
        };
        if !rules::short_read_allowed(matches!(purpose, AccessPurpose::Read), expires_at > now) {
            return Ok(Self::EMPTY);
        }
        let (mut result, granted) = Self::evaluate_authority(context, scope, shares, purpose, now)?;
        result.capabilities = enabled(rules::retain_short_read(granted)).collect();
        result.independent.clear();
        if let Some(deadline) = context.credential_deadline() {
            result.deadline = Some(earliest_clock_deadline(result.deadline, deadline));
        }
        result.revalidate_at = Some(earliest_clock_deadline(result.revalidate_at, expires_at));
        Ok(result)
    }

    // formal: blocked — Grant owner, operator and currently usable organization and share rights. | resource grants | BTreeSet, share iterators, SystemTime and tokio::time::Instant supply grant and clock facts. share_recipient, accumulate_membership and needs_revalidation prove consent, recipient selection and retention of stale evidence until the final grant decision. Grant profiles and each union are proved. Evidence traversal and attribution are open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    fn evaluate_authority(
        context: &CallerContext,
        scope: &ResourceScope,
        shares: &[ResourceShare],
        purpose: AccessPurpose,
        now: SystemTime,
    ) -> Result<(Self, CapabilityGrant), AccessError> {
        let mut result = Self::EMPTY;
        if !context.validate_principal() {
            return Ok((result, rules::NO_GRANT));
        }
        let authority = &context.caller.authorization;
        let same_owner = matches!(&scope.owner, ResourceOwner::Person { subject }
            if subject == &context.caller.subject);
        // Global operator authority remains explicit and grants no sharing,
        // bridge-management, profile-authoring or credential custody privileges.
        let opening = rules::authority_opening(
            same_owner,
            authority.allows(Capability::UseOwnSandboxes),
            || {
                rules::operator_grant(
                    authority.allows(Capability::ReadAllSandboxes),
                    authority.allows(Capability::ControlAnySandbox),
                )
            },
        );
        let (mut grants, read_grants) = match opening {
            AuthorityOpening::Personal(granted) => {
                result.capabilities.extend(enabled(granted));
                result.independent = result.capabilities.clone();
                result.observe_independent(super::ResourceAuthorizationBasis::PersonalOwner);
                return Ok((result, granted));
            }
            AuthorityOpening::Scoped {
                independent,
                read_grants,
            } => (independent, read_grants),
        };
        result.independent.extend(enabled(grants));
        result.observe_independent(super::ResourceAuthorizationBasis::GlobalOperator);
        if !read_grants {
            result.capabilities = result.independent.clone();
            return Ok((result, grants));
        }
        let mut needs_revalidation = false;
        if let ResourceOwner::Organization { subject } = &scope.owner {
            let evidence;
            (evidence, needs_revalidation) = rules::accumulate_membership(
                membership(context, subject, purpose, now),
                needs_revalidation,
            );
            if let Some(evidence) = evidence {
                let granted =
                    rules::organization_owner_grant(evidence.role == OrganizationRole::Admin);
                grants = rules::extend_grant(grants, granted);
                result.observe_membership(evidence, granted, None);
            }
        }
        for share in shares.iter().filter(|share| {
            rules::active_share(
                share.validate(),
                share.owner == scope.owner,
                share.revoked_at.is_none(),
                share.selector.covers(scope),
            )
        }) {
            let recipient = rules::share_recipient(
                share.link.as_ref().map(|link| {
                    (
                        link.accepted_subjects.contains(&context.caller.subject),
                        link.audience.organization(),
                    )
                }),
                &share.target_org_id,
            );
            let organization = match recipient {
                ShareRecipient::Unaccepted => continue,
                ShareRecipient::Organization(organization) => organization,
                ShareRecipient::Link { organization } => {
                    // Explicit Agent-link consent covers the shared home but never
                    // the parent Sandbox's lifecycle or the owner's credentials.
                    let granted = rules::link_grant(share.mode == ShareMode::ViewWrite);
                    if let Some(organization) = organization {
                        let evidence;
                        (evidence, needs_revalidation) = rules::accumulate_membership(
                            membership(context, organization, purpose, now),
                            needs_revalidation,
                        );
                        let Some(evidence) = evidence else { continue };
                        result.observe_membership(evidence, granted, Some(share));
                    } else {
                        result.observe(
                            now + std::time::Duration::from_secs(30),
                            tokio::time::Instant::now() + std::time::Duration::from_secs(30),
                        );
                        result
                            .observations
                            .push(super::ResourceAuthorityObservation {
                                capabilities: enabled(granted).collect(),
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
                    grants = rules::extend_grant(grants, granted);
                    result
                        .share_revisions
                        .push((share.id.clone(), share.revision));
                    continue;
                }
            };
            let evidence;
            (evidence, needs_revalidation) = rules::accumulate_membership(
                membership(context, organization, purpose, now),
                needs_revalidation,
            );
            let Some(evidence) = evidence else { continue };
            let whole_sandbox = matches!(share.selector, ResourceSelector::Sandbox { .. });
            let role_share = share.mode == ShareMode::OrgRoles;
            let admin = evidence.role == OrganizationRole::Admin;
            let isolated = scope.sharing_isolation == SharingIsolation::IndependentlyIsolated;
            let compatible_sandbox = role_share
                && admin
                && !whole_sandbox
                && !isolated
                && rules::has_share_evidence(shares.len(), |index| {
                    let other = &shares[index];
                    let active = rules::active_share(
                        other.validate(),
                        other.owner == scope.owner,
                        other.revoked_at.is_none(),
                        matches!(&other.selector, ResourceSelector::Sandbox { sandbox_id }
                            if sandbox_id == &scope.sandbox_id),
                    );
                    rules::supports_narrow_share(
                        active,
                        other.target_org_id == share.target_org_id,
                        other.mode == ShareMode::OrgRoles,
                    )
                });
            // An unsafe narrow grant never gains interaction, even if a
            // historical creation check ran before the Sandbox changed.
            let access = rules::organization_share(
                role_share,
                admin,
                whole_sandbox,
                isolated,
                compatible_sandbox,
            );
            let granted = rules::shared_grant(whole_sandbox, access);
            grants = rules::extend_grant(grants, granted);
            result.observe_membership(evidence, granted, Some(share));
            result
                .share_revisions
                .push((share.id.clone(), share.revision));
        }
        result.capabilities.extend(enabled(grants));
        if rules::needs_revalidation(!result.capabilities.is_empty(), needs_revalidation) {
            return Err(AccessError::RevalidationRequired);
        }
        Ok((result, grants))
    }

    /// Retained owner-only boundaries use the same personal policy while their
    /// organization/share projections are introduced. No subject-kind inference.
    // formal: blocked — Return the exact independent owner privileges and audit. | resource grants | Authorization::allows supplies current authority and BTreeSet retains the grants. grants_personal_owner, owner_grant and grant_keys prove the gate and assigned privilege profile. The caller and owner input correspondence remains open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    pub fn personal(caller: &Caller, owner: &SubjectId) -> Self {
        let mut result = Self::EMPTY;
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

    // formal: blocked — Give the binding only its permitted Agent or parent capabilities. | resource grants | binding_grant and grant_keys prove the selected privilege profile. BTreeSet retains it and str::to_owned copies the binding ID. The audit fixture pins both the original ID and generation. | authorization::capability_profiles_preserve_exact_grant_sets
    pub fn binding(binding_id: &str, generation: u64, revive_parent: bool) -> Self {
        let mut result = Self::EMPTY;
        result
            .capabilities
            .extend(enabled(rules::binding_grant(revive_parent)));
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
        let mut result = Self::EMPTY;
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

    // formal: core — Borrow the retained observations in their recorded order. | rules::ordered_observations
    pub fn audit_observations(&self) -> &[super::ResourceAuthorityObservation] {
        rules::ordered_observations(&self.observations)
    }

    // formal: blocked — Add an observation only for a nonempty set of independent rights. | resource grants | BTreeSet::iter supplies the ordered independent rights and Vec::push appends the observation. observe_independent proves conditional presence and exact retention of the supplied order and basis. | authorization::audit_observations_separate_operator_and_membership_capabilities
    fn observe_independent(&mut self, basis: super::ResourceAuthorizationBasis) {
        let observation =
            rules::observe_independent(self.independent.iter().copied().collect(), basis);
        if let Some((capabilities, basis)) = observation {
            self.observations.push(super::ResourceAuthorityObservation {
                capabilities,
                basis,
            });
        }
    }

    // formal: blocked — Record the bounded membership lifetime and the exact granted rights. | resource grants | RFC 3339 formatting supplies stored time and Tokio Instant supplies expiry. The deadline merge is proved by earliest_deadline. The exact observation fields and enum projection are open. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    fn observe_membership(
        &mut self,
        evidence: &super::OrganizationMembership,
        granted: CapabilityGrant,
        share: Option<&ResourceShare>,
    ) {
        self.observe(evidence.expires_at, evidence.monotonic_deadline());
        self.observations.push(super::ResourceAuthorityObservation {
            capabilities: enabled(granted).collect(),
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

    // formal: core — Retain the earliest wall and monotonic revocation deadlines separately. | rules::earliest_deadline
    fn observe(&mut self, expires: SystemTime, deadline: tokio::time::Instant) {
        self.revalidate_at = Some(earliest_clock_deadline(self.revalidate_at, expires));
        self.deadline = Some(earliest_clock_deadline(self.deadline, deadline));
    }

    // formal: core — Add the proved owner capabilities to the retained BTreeSet. | rules::owner_grant
    fn grant_owner(&mut self) {
        self.capabilities.extend(enabled(rules::owner_grant()));
    }
}

// formal: blocked — Enumerate each selected capability in declaration order. | grant projection | grant_keys proves the exact correspondence from grant fields to indexed keys. std::iter::Flatten removes absent keys, and the cma-types ResourceCapability enum is outside this crate's Verus import. Literal public profiles pin its declaration-order mapping. | authorization::capability_profiles_preserve_exact_grant_sets
fn enabled(grant: CapabilityGrant) -> impl Iterator<Item = ResourceCapability> {
    rules::grant_keys(
        grant,
        [
            ResourceCapability::ViewDetails,
            ResourceCapability::ViewHistory,
            ResourceCapability::ViewArtifacts,
            ResourceCapability::ViewFiles,
            ResourceCapability::Interact,
            ResourceCapability::ResolveApproval,
            ResourceCapability::OperateAgent,
            ResourceCapability::ManageSandbox,
            ResourceCapability::ManageBridge,
            ResourceCapability::ManageSharing,
        ],
    )
    .into_iter()
    .flatten()
}

// formal: core — Compare the supplied clock value with the retained bound and choose the exact earlier value. | rules::earliest_deadline
fn earliest_clock_deadline<T: Ord + Copy>(retained: Option<T>, supplied: T) -> T {
    let supplied_earlier = retained.is_some_and(|old| supplied < old);
    rules::earliest_deadline(retained, supplied, supplied_earlier)
}

// formal: blocked — Require unique current evidence for the organization, also checking mutation start time. | resource grants | membership_match selects the first matching index and detects duplicates. resolve_membership proves the exact borrowed observation or refusal under the retained facts. SystemTime and Tokio Instant supply freshness. The cma-types credential equality and clock projection remain open. | authorization::identity_issuer_credential_and_org_evidence_cannot_cross_boundaries
fn membership<'a>(
    context: &'a CallerContext,
    organization: &SubjectId,
    purpose: AccessPurpose,
    now: SystemTime,
) -> Result<Option<&'a super::OrganizationMembership>, AccessError> {
    let matches = |index: usize| {
        let evidence = &context.memberships[index];
        &evidence.organization == organization && evidence.credential == context.credential
    };
    let candidate =
        rules::membership_match(context.memberships.len(), matches).map(|(index, single)| {
            let evidence = &context.memberships[index];
            rules::MatchedMembership {
                evidence,
                single,
                current: single && evidence.is_current(&context.credential, now),
                observed_in_operation: !matches!(purpose, AccessPurpose::Mutation { started_at }
                if started_at > now || evidence.observed_at < started_at),
            }
        });
    rules::resolve_membership(candidate, AccessError::RevalidationRequired)
}
