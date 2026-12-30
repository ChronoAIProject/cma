use std::collections::BTreeSet;
use std::time::SystemTime;

use cma_types::resource_access::{
    AccessError, AccessPurpose, OrganizationRole, ResourceCapability, ResourceOwner, ResourceScope,
    ResourceSelector, ResourceShare, ShareMode, SharingIsolation,
};
use cma_types::{Caller, Capability, SubjectId};

use crate::{
    rules::{self, AuthorityOpening, CapabilityGrant, ShareRecipient},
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
        let deadline_live = self
            .deadline
            .map(|deadline| tokio::time::Instant::now() < deadline);
        rules::allows_capability(independent, present, deadline_live)
    }

    // formal: core — Return the exact typed refusal using the BTreeSet grant count. | rules::require_capability
    pub fn require(&self, capability: ResourceCapability) -> Result<(), AccessError> {
        rules::require_capability(
            self.allows(capability),
            self.capabilities.contains(&capability),
            self.capabilities.len(),
        )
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
    // formal: blocked — Restrict a request-bound credential to live details and history grants. | resource grants | short_read_allowed checks eligibility, retain_short_read proves the exact grant intersection and earliest_deadline selects the clock bounds. SystemTime and Tokio Instant supply expiry. credential_expiration preserves the original source deadline. | request_read::short_read_authority_never_inherits_owner_write_capabilities_or_unbounded_lifetime
    pub fn evaluate(
        context: &CallerContext,
        scope: &ResourceScope,
        shares: &[ResourceShare],
        purpose: AccessPurpose,
        now: SystemTime,
    ) -> Result<Self, AccessError> {
        let Some(expires_at) = rules::request_bound_expiration(&context.credential_source) else {
            return Self::evaluate_authority(context, scope, shares, purpose, now)
                .map(|(result, _)| result);
        };
        if !rules::short_read_allowed(
            purpose,
            crate::context::wall_nanos(now),
            crate::context::wall_nanos(expires_at),
        ) {
            return Ok(Self::EMPTY);
        }
        let (mut result, granted) = Self::evaluate_authority(context, scope, shares, purpose, now)?;
        let (granted, independent) = rules::retain_short_read(granted);
        result.capabilities = enabled(granted).collect();
        result.independent = enabled(independent).collect();
        if let Some(deadline) = context.credential_deadline() {
            result.deadline = Some(crate::context::earliest_monotonic(
                result.deadline,
                deadline,
            ));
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
        let same_owner = rules::matches_personal_owner(&context.caller.subject, &scope.owner);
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
                rules::share_scope_matches(&share.owner, Some(&share.selector), scope),
                share.revoked_at.is_none(),
                true,
            )
        }) {
            let recipient = rules::share_recipient(
                share.link.as_ref().map(|link| {
                    (
                        rules::accepted_home_subject(
                            Some(&link.accepted_subjects),
                            &context.caller.subject,
                        ),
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
                    let granted = rules::link_grant(share.mode);
                    if let Some(organization) = organization {
                        let evidence;
                        (evidence, needs_revalidation) = rules::accumulate_membership(
                            membership(context, organization, purpose, now),
                            needs_revalidation,
                        );
                        let Some(evidence) = evidence else { continue };
                        result.observe_membership(evidence, granted, Some(share));
                    } else {
                        let lifetime = std::time::Duration::from_secs(rules::direct_link_seconds());
                        result.observe(now + lifetime, tokio::time::Instant::now() + lifetime);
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
                        rules::share_scope_matches(&other.owner, None, scope),
                        other.revoked_at.is_none(),
                        true,
                    );
                    rules::supports_narrow_share(
                        active,
                        &other.selector,
                        &scope.sandbox_id,
                        other.mode,
                        &other.target_org_id,
                        &share.target_org_id,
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
            let granted = rules::organization_share_capabilities(&share.selector, access);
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
            rules::same_subject(&caller.subject, owner),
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
    // formal: blocked — Attach the requested already-authorized capability to an owner launch. | resource grants | guild_launch_grants proves the exact single requested capability. BTreeSet retains it and observe_independent preserves the audit payload. | authorization::audit_org_owner_and_unsafe_narrow_share_never_invent_capabilities
    pub fn guild_launch(capability: ResourceCapability) -> Self {
        let mut result = Self::EMPTY;
        let (capabilities, guild_launch) = rules::guild_launch_grants(capability);
        result.capabilities.extend(capabilities);
        result.independent = result.capabilities.clone();
        result.observe_independent(super::ResourceAuthorizationBasis::PersonalOwner);
        result.guild_launch = guild_launch;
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
        self.deadline = Some(crate::context::earliest_monotonic(self.deadline, deadline));
    }

    // formal: core — Add the proved owner capabilities to the retained BTreeSet. | rules::owner_grant
    fn grant_owner(&mut self) {
        self.capabilities.extend(enabled(rules::owner_grant()));
    }
}

// formal: core — Enumerate exactly the verified public capabilities in declaration order. std::iter::Flatten omits absent grants. | rules::grant_keys
fn enabled(grant: CapabilityGrant) -> impl Iterator<Item = ResourceCapability> {
    rules::grant_keys(grant).into_iter().flatten()
}

// formal: core — Compare the supplied clock value with the retained bound and choose the exact earlier value. | rules::earliest_deadline
fn earliest_clock_deadline(retained: Option<SystemTime>, supplied: SystemTime) -> SystemTime {
    rules::earliest_deadline(
        retained.map(|clock| (crate::context::wall_nanos(clock), clock)),
        (crate::context::wall_nanos(supplied), supplied),
    )
}

// formal: blocked — Require unique current evidence for the organization, also checking mutation start time. | resource grants | membership_match selects the first matching index and detects duplicates. resolve_membership proves the exact borrowed observation or refusal under the retained facts. SystemTime and Tokio Instant supply the clocks. membership_in_operation proves both required mutation time comparisons before resolve_membership decides. | authorization::identity_issuer_credential_and_org_evidence_cannot_cross_boundaries
fn membership<'a>(
    context: &'a CallerContext,
    organization: &SubjectId,
    purpose: AccessPurpose,
    now: SystemTime,
) -> Result<Option<&'a super::OrganizationMembership>, AccessError> {
    let matches = |index: usize| {
        let evidence = &context.memberships[index];
        rules::same_subject(&evidence.organization, organization)
            && rules::same_membership_credential(&evidence.credential, &context.credential)
    };
    let candidate =
        rules::membership_match(context.memberships.len(), matches).map(|(index, single)| {
            let evidence = &context.memberships[index];
            rules::MatchedMembership {
                evidence,
                single,
                current: single && evidence.is_current(&context.credential, now),
                observed_in_operation: rules::membership_in_operation(
                    match purpose {
                        AccessPurpose::Read => None,
                        AccessPurpose::Mutation { started_at } => {
                            Some(crate::context::wall_nanos(started_at))
                        }
                    },
                    crate::context::wall_nanos(evidence.observed_at),
                    crate::context::wall_nanos(now),
                ),
            }
        });
    rules::resolve_membership(candidate, AccessError::RevalidationRequired)
}
