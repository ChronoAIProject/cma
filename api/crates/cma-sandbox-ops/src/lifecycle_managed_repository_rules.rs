//! Bind retained managed repository authorization and runtime image to the request.

use crate::credential_material_rules::{github_connection_matches, RepositoryRequirement};
use crate::lifecycle_readiness_rules::lifecycle_commit;
use crate::outbox_debt_write_rules::debt_lease_text;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_managed_repository_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LifecycleManagedRepositoryRequest<'a> {
    pub owner: &'a str,
    pub repository: &'a str,
    pub requirement: RepositoryRequirement,
    pub connection: Option<&'a str>,
    pub commit: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LifecycleManagedRepositoryPin<'a> {
    pub owner: &'a str,
    pub repository: &'a str,
    pub requirement: RepositoryRequirement,
    pub service: &'a str,
    pub connection: &'a str,
    pub commit: &'a str,
}

// Rule — Retained authorization must bind the same owner, repository, GitHub
// requirement, selected connection and commit. An omitted requested connection
// accepts the original pinned selection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_managed_repository_matches_rule(request, retained, result)))]
pub fn lifecycle_managed_repository_matches(
    request: LifecycleManagedRepositoryRequest<'_>,
    retained: Option<LifecycleManagedRepositoryPin<'_>>,
) -> bool {
    let Some(pin) = retained else {
        return true;
    };
    let selected = match request.connection {
        Some(id) => id,
        None => pin.connection,
    };
    let same_requirement = matches!(
        (request.requirement, pin.requirement),
        (
            RepositoryRequirement::PublicRepositoryWrite,
            RepositoryRequirement::PublicRepositoryWrite
        ) | (
            RepositoryRequirement::PrivateRepositoryRead,
            RepositoryRequirement::PrivateRepositoryRead
        )
    );
    request.owner == pin.owner
        && request.repository == pin.repository
        && same_requirement
        && github_connection_matches(pin.service, pin.connection, selected)
        && match request.commit {
            Some(commit) => commit == pin.commit,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleManagedImage<'a> {
    Unconfigured,
    Unsupported,
    Qualified(&'a str),
}

// Rule — The retained image takes priority over the requested and default
// images. Only an exact request agreement and roster member may proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_managed_image_rule(configured, retained, requested, result)))]
pub fn lifecycle_managed_image<'a>(
    configured: Option<(&'a str, &[&'a str])>,
    retained: Option<&'a str>,
    requested: Option<&'a str>,
) -> LifecycleManagedImage<'a> {
    let Some((default, qualified)) = configured else {
        return LifecycleManagedImage::Unconfigured;
    };
    let selected = match (retained, requested) {
        (Some(image), _) | (None, Some(image)) => image,
        (None, None) => default,
    };
    let request_agrees = match requested {
        Some(request) => request == selected,
        None => true,
    };
    if !request_agrees || !debt_lease_text(qualified, selected) {
        return LifecycleManagedImage::Unsupported;
    }
    LifecycleManagedImage::Qualified(selected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleRepositoryMode {
    Legacy,
    PromptRepository,
    ManagedRepository,
    RepositoryChoice,
    PublicRepository,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LifecycleRepositoryPreflight {
    pub mode: LifecycleRepositoryMode,
    pub request_sandbox: bool,
    pub request_workspace: bool,
    pub repository: bool,
    pub requested_operation: bool,
    pub requested_connection: bool,
    pub retained_public_pin: bool,
    pub retained_managed_pin: bool,
    pub retained_commit: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleRepositoryRoute {
    Skip,
    PublicAuthorityConflict,
    PublicModeConflict,
    RetryPublic,
    PublicOrWait,
    PublicOrManaged,
    WaitForPublic,
    SwitchToManaged,
    Managed,
    LegacyCommit,
}

// Rule — A new repository profile follows the original retained authority or
// its requested mode. Public preparation is exclusive of connection authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_repository_preflight_rule(input, result)))]
pub fn lifecycle_repository_preflight(
    input: LifecycleRepositoryPreflight,
) -> LifecycleRepositoryRoute {
    use LifecycleRepositoryMode as Mode;
    use LifecycleRepositoryRoute as Route;

    if !input.repository
        || input.request_sandbox
        || input.request_workspace
        || matches!(input.mode, Mode::Legacy)
    {
        return Route::Skip;
    }

    let connection_selected = input.requested_operation || input.requested_connection;
    let bound_to_connection =
        connection_selected || input.retained_managed_pin || input.retained_commit;
    match input.mode {
        Mode::PublicRepository | Mode::RepositoryChoice => {
            if input.retained_public_pin {
                return if bound_to_connection {
                    Route::PublicAuthorityConflict
                } else {
                    Route::RetryPublic
                };
            }
            match (input.mode, bound_to_connection) {
                (Mode::PublicRepository, true) => Route::WaitForPublic,
                (Mode::PublicRepository, false) => Route::PublicOrWait,
                (_, true) => Route::SwitchToManaged,
                (_, false) => Route::PublicOrManaged,
            }
        }
        _ if input.retained_public_pin => Route::PublicModeConflict,
        Mode::ManagedRepository => Route::Managed,
        _ if connection_selected || input.retained_managed_pin => Route::Managed,
        _ => Route::LegacyCommit,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleLegacyRepository<'a> {
    Skip,
    ExistingCommit(&'a str),
    Resolve,
}

// Rule — A task may use its retained commit. A new probe is needed only
// before allocating a Sandbox with no retained commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_legacy_repository_rule(message, retained, recorded_sandbox, probe, result)))]
pub fn lifecycle_legacy_repository<'a>(
    message: bool,
    retained: Option<&'a str>,
    recorded_sandbox: bool,
    probe: bool,
) -> LifecycleLegacyRepository<'a> {
    if !message {
        return LifecycleLegacyRepository::Skip;
    }
    if let Some(commit) = retained {
        return LifecycleLegacyRepository::ExistingCommit(commit);
    }
    if recorded_sandbox || !probe {
        LifecycleLegacyRepository::Skip
    } else {
        LifecycleLegacyRepository::Resolve
    }
}

// Rule — An existing managed pin can proceed without the new-pin feature setting.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_managed_repository_enabled_rule(pin, enabled, result)))]
pub fn lifecycle_managed_repository_enabled(pin: bool, enabled: Option<bool>) -> bool {
    pin || matches!(enabled, Some(true))
}

// Rule — Accept the existing Git object ID encodings and return their exact
// lowercase hexadecimal spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_normalized_commit_rule(commit, result)))]
pub fn lifecycle_normalized_commit(commit: &[u8]) -> Option<Vec<u8>> {
    if !lifecycle_commit(commit) {
        return None;
    }
    let mut normalized = Vec::with_capacity(commit.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= commit.len(),
        normalized@.len() == index,
        forall|j: int| 0 <= j < index
            ==> #[trigger] normalized@[j] == canonical_commit_byte(commit@[j]),
        decreases commit.len() - index,
    ))]
    while index < commit.len() {
        let byte = commit[index];
        normalized.push(match byte {
            b'A'..=b'F' => byte + (b'a' - b'A'),
            _ => byte,
        });
        index += 1;
    }
    Some(normalized)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifecycleRepositoryProof<'a> {
    pub commit: &'a str,
    pub connection: &'a str,
    pub repository: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifecycleRepositoryRepair<'a> {
    pub connection: &'a str,
    pub required_scope: &'a str,
    pub manage_url: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleRepositoryObservation<'a> {
    Verified(LifecycleRepositoryProof<'a>),
    RepositoryUnavailable,
    ReferenceUnavailable,
    MissingConnection,
    InsufficientScope(LifecycleRepositoryRepair<'a>),
    ScopeSatisfied,
    VerificationUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleRepositoryResponse<'a> {
    Publish(LifecycleRepositoryProof<'a>),
    RepositoryUnavailable,
    ReferenceUnavailable,
    MissingConnection,
    Repair(LifecycleRepositoryRepair<'a>),
    VerificationUnavailable,
}

// Rule — Only the verified repository result can publish. A scope observation
// does not authorize publication. An insufficient scope retains the exact repair.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_managed_repository_response_rule(observation, result)))]
pub fn lifecycle_managed_repository_response(
    observation: LifecycleRepositoryObservation<'_>,
) -> LifecycleRepositoryResponse<'_> {
    use LifecycleRepositoryObservation as Seen;
    use LifecycleRepositoryResponse as Reply;
    match observation {
        Seen::Verified(proof) => Reply::Publish(proof),
        Seen::RepositoryUnavailable => Reply::RepositoryUnavailable,
        Seen::ReferenceUnavailable => Reply::ReferenceUnavailable,
        Seen::MissingConnection => Reply::MissingConnection,
        Seen::InsufficientScope(repair) => Reply::Repair(repair),
        Seen::ScopeSatisfied | Seen::VerificationUnavailable => Reply::VerificationUnavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleAuthoringResolution<'a> {
    Resolved(&'a [u8]),
    TimedOut,
    Unavailable,
    InvalidResponse,
    InvalidQuery,
    SkillsAuthorizationRequired,
    RepositoryNotFound,
    ReferenceNotFound,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleAuthoringRefusal {
    RepositoryUnavailable,
    ReferenceUnavailable,
    VerificationUnavailable,
}

// Rule — A legacy authoring response carries a normalized commit, one of the
// two original absence errors, or the original unavailable disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_legacy_repository_response_rule(observation, result)))]
pub fn lifecycle_legacy_repository_response(
    observation: LifecycleAuthoringResolution<'_>,
) -> Result<Vec<u8>, LifecycleAuthoringRefusal> {
    use LifecycleAuthoringRefusal as Refusal;
    use LifecycleAuthoringResolution as Seen;
    match observation {
        Seen::Resolved(commit) => match lifecycle_normalized_commit(commit) {
            Some(normalized) => Ok(normalized),
            None => Err(Refusal::VerificationUnavailable),
        },
        Seen::RepositoryNotFound => Err(Refusal::RepositoryUnavailable),
        Seen::ReferenceNotFound => Err(Refusal::ReferenceUnavailable),
        Seen::TimedOut
        | Seen::Unavailable
        | Seen::InvalidResponse
        | Seen::InvalidQuery
        | Seen::SkillsAuthorizationRequired => Err(Refusal::VerificationUnavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifecycleRepositoryConnection<'a> {
    pub connection: &'a str,
    pub repository: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleRepositoryPinAction<'a> {
    Keep(LifecycleRepositoryConnection<'a>),
    Record(LifecycleRepositoryConnection<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleRepositorySetup {
    OriginalTask,
    RepositoryReady,
    RepositoryAndDesktopReady,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LifecycleRepositoryPublication<'a> {
    pub commit: Vec<u8>,
    pub binding: LifecycleRepositoryPinAction<'a>,
    pub setup: LifecycleRepositorySetup,
}

// Rule — Publish only a normalized verified commit. Preserve any retained
// connection and use a setup message only when the original request has no task.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_managed_repository_publication_rule(proof, retained, task, desktop, result)))]
pub fn lifecycle_managed_repository_publication<'a>(
    proof: LifecycleRepositoryProof<'a>,
    retained: Option<LifecycleRepositoryConnection<'a>>,
    task: bool,
    desktop: bool,
) -> Option<LifecycleRepositoryPublication<'a>> {
    let Some(commit) = lifecycle_normalized_commit(proof.commit.as_bytes()) else {
        return None;
    };
    let binding = match retained {
        Some(binding) => LifecycleRepositoryPinAction::Keep(binding),
        None => LifecycleRepositoryPinAction::Record(LifecycleRepositoryConnection {
            connection: proof.connection,
            repository: proof.repository,
        }),
    };
    let setup = match (task, desktop) {
        (true, _) => LifecycleRepositorySetup::OriginalTask,
        (false, true) => LifecycleRepositorySetup::RepositoryAndDesktopReady,
        (false, false) => LifecycleRepositorySetup::RepositoryReady,
    };
    Some(LifecycleRepositoryPublication {
        commit,
        binding,
        setup,
    })
}

// Rule — Add GitHub to the connection repair profile only if its exact
// service ID does not already appear anywhere in the original roster.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_repository_profile_adds_github_rule(scopes, result)))]
pub fn lifecycle_repository_profile_adds_github(scopes: &[&str]) -> bool {
    !debt_lease_text(scopes, "api-github")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleRepositoryConnectionObservation {
    Successful,
    MissingConnections,
    MissingCredentialSetup,
    OtherFailure,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleRepositoryConnectionAction {
    Continue,
    OfferRepair,
    Refuse,
}

// Rule — A verified repository connection continues. Only missing connections
// or credential setup can create the original repair profile.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_repository_connection_action_rule(observed, result)))]
pub fn lifecycle_repository_connection_action(
    observed: LifecycleRepositoryConnectionObservation,
) -> LifecycleRepositoryConnectionAction {
    use LifecycleRepositoryConnectionAction as Action;
    use LifecycleRepositoryConnectionObservation as Seen;
    match observed {
        Seen::Successful => Action::Continue,
        Seen::MissingConnections | Seen::MissingCredentialSetup => Action::OfferRepair,
        Seen::OtherFailure => Action::Refuse,
    }
}

// Rule — Use the exact requested GitHub requirement, or private read when the
// request omits it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_repository_requirement_rule(requested, result)))]
pub fn lifecycle_repository_requirement(
    requested: Option<RepositoryRequirement>,
) -> RepositoryRequirement {
    match requested {
        Some(requirement) => requirement,
        None => RepositoryRequirement::PrivateRepositoryRead,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LifecycleManagedCredential<'a> {
    pub pin: LifecycleManagedRepositoryPin<'a>,
    pub image: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleManagedVerification<'a> {
    AuthorityConflict,
    VerificationUnavailable,
    RuntimeUnsupported,
    Observe {
        image: &'a str,
        selected_connection: Option<&'a str>,
    },
}

// Rule — Retained authorization must match before considering the configured
// image. The verified image and the original retained selection reach the broker together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_managed_verification_rule(request, retained, configured, requested_image, result)))]
pub fn lifecycle_managed_verification<'a>(
    request: LifecycleManagedRepositoryRequest<'a>,
    retained: Option<LifecycleManagedCredential<'a>>,
    configured: Option<(&'a str, &[&'a str])>,
    requested_image: Option<&'a str>,
) -> LifecycleManagedVerification<'a> {
    let (pin, retained_image) = match retained {
        Some(binding) => (Some(binding.pin), Some(binding.image)),
        None => (None, None),
    };
    if !lifecycle_managed_repository_matches(request, pin) {
        return LifecycleManagedVerification::AuthorityConflict;
    }
    match lifecycle_managed_image(configured, retained_image, requested_image) {
        LifecycleManagedImage::Unconfigured => {
            LifecycleManagedVerification::VerificationUnavailable
        }
        LifecycleManagedImage::Unsupported => LifecycleManagedVerification::RuntimeUnsupported,
        LifecycleManagedImage::Qualified(image) => LifecycleManagedVerification::Observe {
            image,
            selected_connection: match pin {
                Some(pin) => Some(pin.connection),
                None => None,
            },
        },
    }
}
