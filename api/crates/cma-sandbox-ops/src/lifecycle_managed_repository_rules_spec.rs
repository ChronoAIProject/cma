use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn lifecycle_managed_repository_matches_rule(
    request: LifecycleManagedRepositoryRequest, retained: Option<LifecycleManagedRepositoryPin>,
    result: bool,
) -> bool {
    result <==> match retained {
        None => true,
        Some(pin) =>
            (request.owner@, request.repository@, request.requirement)
            == (pin.owner@, pin.repository@, pin.requirement)
            && request.commit.is_some() && request.commit.unwrap()@ == pin.commit@
            && pin.service@ == "api-github"@
            && (request.connection.is_none() || request.connection.unwrap()@ == pin.connection@),
    }
}

pub open spec fn managed_image_selection<'a>(
    default: &'a str, retained: Option<&'a str>, requested: Option<&'a str>,
) -> &'a str {
    match retained {
        Some(image) => image,
        None => match requested {
            Some(image) => image,
            None => default,
        },
    }
}

pub open spec fn lifecycle_managed_image_rule(
    configured: Option<(&str, &[&str])>, retained: Option<&str>, requested: Option<&str>,
    result: LifecycleManagedImage,
) -> bool {
    match configured {
        None => result is Unconfigured,
        Some((default, qualified)) => {
            let selected = managed_image_selection(default, retained, requested);
            let supported =
                (requested.is_none() || requested.unwrap()@ == selected@)
                && (exists|i: int| 0 <= i < qualified@.len() && (#[trigger] qualified@[i])@ == selected@);
            match result {
                LifecycleManagedImage::Qualified(image) => supported && image == selected,
                LifecycleManagedImage::Unsupported => !supported,
                LifecycleManagedImage::Unconfigured => false,
            }
        },
    }
}


pub open spec fn lifecycle_repository_preflight_rule(
    input: LifecycleRepositoryPreflight, result: LifecycleRepositoryRoute,
) -> bool {
    let preflight = input.repository && !input.request_sandbox && !input.request_workspace
        && !(input.mode is Legacy);
    let public_mode = input.mode is PublicRepository || input.mode is RepositoryChoice;
    let connection_selected = input.requested_operation || input.requested_connection;
    let public_authority = !(input.retained_managed_pin || connection_selected || input.retained_commit);
    match result {
        LifecycleRepositoryRoute::Skip => !preflight,
        LifecycleRepositoryRoute::PublicAuthorityConflict =>
            preflight && public_mode && input.retained_public_pin && !public_authority,
        LifecycleRepositoryRoute::PublicModeConflict =>
            preflight && !public_mode && input.retained_public_pin,
        LifecycleRepositoryRoute::RetryPublic =>
            preflight && public_mode && input.retained_public_pin && public_authority,
        LifecycleRepositoryRoute::PublicOrWait =>
            preflight && input.mode is PublicRepository && !input.retained_public_pin && public_authority,
        LifecycleRepositoryRoute::PublicOrManaged =>
            preflight && input.mode is RepositoryChoice && !input.retained_public_pin && public_authority,
        LifecycleRepositoryRoute::WaitForPublic =>
            preflight && input.mode is PublicRepository && !input.retained_public_pin && !public_authority,
        LifecycleRepositoryRoute::SwitchToManaged =>
            preflight && input.mode is RepositoryChoice && !input.retained_public_pin && !public_authority,
        LifecycleRepositoryRoute::Managed =>
            preflight && !public_mode && !input.retained_public_pin
            && (input.mode is ManagedRepository || connection_selected || input.retained_managed_pin),
        LifecycleRepositoryRoute::LegacyCommit =>
            preflight && input.mode is PromptRepository && !input.retained_public_pin
            && !(connection_selected || input.retained_managed_pin),
    }
}

pub open spec fn lifecycle_legacy_repository_rule(
    message: bool, retained: Option<&str>, recorded_sandbox: bool, probe: bool,
    result: LifecycleLegacyRepository,
) -> bool {
    match result {
        LifecycleLegacyRepository::Skip =>
            !message || (retained.is_none() && (recorded_sandbox || !probe)),
        LifecycleLegacyRepository::ExistingCommit(commit) => message && retained == Some(commit),
        LifecycleLegacyRepository::Resolve =>
            message && retained.is_none() && !recorded_sandbox && probe,
    }
}

pub open spec fn lifecycle_managed_repository_enabled_rule(
    pin: bool, enabled: Option<bool>, result: bool,
) -> bool {
    result == (pin || (enabled is Some && enabled.unwrap()))
}


pub open spec fn canonical_commit_byte(byte: u8) -> u8 {
    if 65 <= byte <= 70 {
        (byte as int + 32) as u8
    } else {
        byte
    }
}

pub open spec fn valid_repository_commit(commit: Seq<u8>) -> bool {
    (commit.len() == 40 || commit.len() == 64)
        && forall|j: int| 0 <= j < commit.len()
            ==> crate::lifecycle_readiness_rules::commit_hex(#[trigger] commit[j])
}

pub open spec fn lifecycle_normalized_commit_rule(commit: &[u8], result: Option<Vec<u8>>) -> bool {
    match result {
        None => !valid_repository_commit(commit@),
        Some(normalized) => valid_repository_commit(commit@)
            && normalized@.len() == commit@.len()
            && (forall|j: int| 0 <= j < normalized@.len()
                ==> #[trigger] normalized@[j] == canonical_commit_byte(commit@[j])),
    }
}


pub open spec fn lifecycle_managed_repository_response_rule(
    observation: LifecycleRepositoryObservation, result: LifecycleRepositoryResponse,
) -> bool {
    match result {
        LifecycleRepositoryResponse::Publish(proof) =>
            observation == LifecycleRepositoryObservation::Verified(proof),
        LifecycleRepositoryResponse::Repair(repair) =>
            observation == LifecycleRepositoryObservation::InsufficientScope(repair),
        LifecycleRepositoryResponse::RepositoryUnavailable => observation is RepositoryUnavailable,
        LifecycleRepositoryResponse::ReferenceUnavailable => observation is ReferenceUnavailable,
        LifecycleRepositoryResponse::MissingConnection => observation is MissingConnection,
        LifecycleRepositoryResponse::VerificationUnavailable =>
            observation is ScopeSatisfied || observation is VerificationUnavailable,
    }
}

pub open spec fn lifecycle_legacy_repository_response_rule(
    observation: LifecycleAuthoringResolution, result: Result<Vec<u8>, LifecycleAuthoringRefusal>,
) -> bool {
    match result {
        Ok(commit) => match observation {
            LifecycleAuthoringResolution::Resolved(raw) =>
                lifecycle_normalized_commit_rule(raw, Some(commit)),
            _ => false,
        },
        Err(LifecycleAuthoringRefusal::RepositoryUnavailable) => observation is RepositoryNotFound,
        Err(LifecycleAuthoringRefusal::ReferenceUnavailable) => observation is ReferenceNotFound,
        Err(LifecycleAuthoringRefusal::VerificationUnavailable) =>
            match observation {
                LifecycleAuthoringResolution::Resolved(commit) => !valid_repository_commit(commit@),
                _ => !(observation is RepositoryNotFound || observation is ReferenceNotFound),
            },
    }
}


pub open spec fn repository_setup_rule(task: bool, desktop: bool, setup: LifecycleRepositorySetup) -> bool {
    match setup {
        LifecycleRepositorySetup::OriginalTask => task,
        LifecycleRepositorySetup::RepositoryReady => !task && !desktop,
        LifecycleRepositorySetup::RepositoryAndDesktopReady => !task && desktop,
    }
}

pub open spec fn lifecycle_managed_repository_publication_rule(
    proof: LifecycleRepositoryProof, retained: Option<LifecycleRepositoryConnection>,
    task: bool, desktop: bool, result: Option<LifecycleRepositoryPublication>,
) -> bool {
    match result {
        None => !valid_repository_commit(proof.commit.spec_bytes()),
        Some(publication) =>
            valid_repository_commit(proof.commit.spec_bytes())
            && publication.commit@.len() == proof.commit.spec_bytes().len()
            && (forall|j: int| 0 <= j < publication.commit@.len()
                ==> #[trigger] publication.commit@[j] == canonical_commit_byte(proof.commit.spec_bytes()[j]))
            && repository_setup_rule(task, desktop, publication.setup)
            && match publication.binding {
                LifecycleRepositoryPinAction::Keep(binding) => retained == Some(binding),
                LifecycleRepositoryPinAction::Record(binding) => retained.is_none()
                    && (binding.connection, binding.repository) == (proof.connection, proof.repository),
            },
    }
}


pub open spec fn lifecycle_repository_profile_adds_github_rule(scopes: &[&str], result: bool) -> bool {
    result <==> forall|i: int| 0 <= i < scopes@.len() ==> (#[trigger] scopes@[i])@ != "api-github"@
}

pub open spec fn lifecycle_repository_connection_action_rule(
    observed: LifecycleRepositoryConnectionObservation, result: LifecycleRepositoryConnectionAction,
) -> bool {
    match result {
        LifecycleRepositoryConnectionAction::Continue => observed is Successful,
        LifecycleRepositoryConnectionAction::OfferRepair => observed is MissingConnections || observed is MissingCredentialSetup,
        LifecycleRepositoryConnectionAction::Refuse => observed is OtherFailure,
    }
}


pub open spec fn lifecycle_repository_requirement_rule(
    requested: Option<RepositoryRequirement>, result: RepositoryRequirement,
) -> bool {
    requested == Some(result) || (requested.is_none() && result is PrivateRepositoryRead)
}


pub open spec fn lifecycle_managed_verification_rule(
    request: LifecycleManagedRepositoryRequest, retained: Option<LifecycleManagedCredential>,
    configured: Option<(&str, &[&str])>, requested_image: Option<&str>,
    result: LifecycleManagedVerification,
) -> bool {
    let (pin, image, selected) = match retained {
        Some(binding) => (Some(binding.pin), Some(binding.image), Some(binding.pin.connection)),
        None => (None, None, None),
    };
    let allowed = lifecycle_managed_repository_matches_rule(request, pin, true);
    match result {
        LifecycleManagedVerification::AuthorityConflict => !allowed,
        LifecycleManagedVerification::VerificationUnavailable =>
            allowed && configured.is_none(),
        LifecycleManagedVerification::RuntimeUnsupported =>
            allowed && lifecycle_managed_image_rule(configured, image, requested_image, LifecycleManagedImage::Unsupported),
        LifecycleManagedVerification::Observe { image: admitted_image, selected_connection } =>
            allowed && lifecycle_managed_image_rule(configured, image, requested_image, LifecycleManagedImage::Qualified(admitted_image))
                && selected_connection == selected,
    }
}

}
