use cma_sandbox_ops::credential_material_rules::RepositoryRequirement::*;
use cma_sandbox_ops::lifecycle_managed_repository_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_managed_repository_matches_rule(owner: &str, foreign: &str, url: &str, commit: &str, id: &str)
    requires owner@ != foreign@
{
    let request = LifecycleManagedRepositoryRequest {
        owner, repository: url, requirement: PrivateRepositoryRead,
        connection: Some(id), commit: Some(commit),
    };
    let pin = LifecycleManagedRepositoryPin {
        owner, repository: url, requirement: PrivateRepositoryRead,
        service: "api-github", connection: id, commit,
    };
    let exact = lifecycle_managed_repository_matches(request, Some(pin));
    let absent = lifecycle_managed_repository_matches(request, None);
    let wrong_owner = lifecycle_managed_repository_matches(request, Some(LifecycleManagedRepositoryPin { owner: foreign, ..pin }));
    let wrong_requirement = lifecycle_managed_repository_matches(request, Some(LifecycleManagedRepositoryPin { requirement: PublicRepositoryWrite, ..pin }));
    let unselected = lifecycle_managed_repository_matches(LifecycleManagedRepositoryRequest { connection: None, ..request }, Some(pin));
    let no_commit = lifecycle_managed_repository_matches(LifecycleManagedRepositoryRequest { commit: None, ..request }, Some(pin));
    assert(exact && absent && !wrong_owner && !wrong_requirement && unselected && !no_commit); // checks lifecycle_managed_repository_matches_rule with lifecycle_managed_repository_client::check_lifecycle_managed_repository_matches_rule in lifecycle_validation::managed_repository_pin_keeps_each_original_binding
}

pub fn check_lifecycle_managed_image_rule(default: &str, requested: &str, retained: &str)
    requires default@ != requested@, default@ != retained@, requested@ != retained@
{
    let roster = [default, requested, retained];
    let without_retained = [default, requested];
    let roster = &roster[..];
    let without_retained = &without_retained[..];
    proof {
        assert(roster@.len() == 3 && roster@[0] == default && roster@[1] == requested && roster@[2] == retained);
        assert(without_retained@.len() == 2 && without_retained@[0] == default && without_retained@[1] == requested);
        assert(exists|i: int| 0 <= i < roster@.len() && (#[trigger] roster@[i])@ == default@) by { assert(roster@[0]@ == default@); }
        assert(exists|i: int| 0 <= i < roster@.len() && (#[trigger] roster@[i])@ == requested@) by { assert(roster@[1]@ == requested@); }
        assert(exists|i: int| 0 <= i < roster@.len() && (#[trigger] roster@[i])@ == retained@) by { assert(roster@[2]@ == retained@); }
        assert(forall|i: int| 0 <= i < without_retained@.len() ==> (#[trigger] without_retained@[i])@ != retained@);
    }
    let configured = Some((default, roster));
    let default_image = lifecycle_managed_image(configured, None, None);
    let requested_image = lifecycle_managed_image(configured, None, Some(requested));
    let retained_image = lifecycle_managed_image(configured, Some(retained), None);
    let mismatch = lifecycle_managed_image(configured, Some(retained), Some(requested));
    let unqualified = lifecycle_managed_image(Some((default, without_retained)), Some(retained), None);
    let unavailable = lifecycle_managed_image(None, Some(retained), None);
    assert(default_image == LifecycleManagedImage::Qualified(default) && requested_image == LifecycleManagedImage::Qualified(requested) && retained_image == LifecycleManagedImage::Qualified(retained) && mismatch is Unsupported && unqualified is Unsupported && unavailable is Unconfigured); // checks lifecycle_managed_image_rule with lifecycle_managed_repository_client::check_lifecycle_managed_image_rule in lifecycle_validation::managed_repository_image_uses_the_exact_qualified_source
}


pub fn check_lifecycle_repository_preflight_rule() {
    use LifecycleRepositoryMode::*;
    use LifecycleRepositoryRoute as Route;
    let base = LifecycleRepositoryPreflight {
        mode: RepositoryChoice, request_sandbox: false, request_workspace: false,
        repository: true, requested_operation: false, requested_connection: false,
        retained_public_pin: false, retained_managed_pin: false, retained_commit: false,
    };
    let no_repository = lifecycle_repository_preflight(LifecycleRepositoryPreflight { repository: false, ..base });
    let existing_workspace = lifecycle_repository_preflight(LifecycleRepositoryPreflight { request_workspace: true, ..base });
    let choice = lifecycle_repository_preflight(base);
    let public_only = lifecycle_repository_preflight(LifecycleRepositoryPreflight { mode: PublicRepository, ..base });
    let public_wait = lifecycle_repository_preflight(LifecycleRepositoryPreflight { mode: PublicRepository, retained_commit: true, ..base });
    let managed_fallback = lifecycle_repository_preflight(LifecycleRepositoryPreflight { retained_commit: true, ..base });
    let public_retry = lifecycle_repository_preflight(LifecycleRepositoryPreflight { retained_public_pin: true, ..base });
    let incompatible_authority = lifecycle_repository_preflight(LifecycleRepositoryPreflight { retained_public_pin: true, requested_connection: true, ..base });
    let incompatible_mode = lifecycle_repository_preflight(LifecycleRepositoryPreflight { mode: ManagedRepository, retained_public_pin: true, ..base });
    let explicit_managed = lifecycle_repository_preflight(LifecycleRepositoryPreflight { mode: ManagedRepository, ..base });
    let legacy_commit = lifecycle_repository_preflight(LifecycleRepositoryPreflight { mode: PromptRepository, retained_commit: true, ..base });
    assert(no_repository == Route::Skip && existing_workspace == Route::Skip && choice == Route::PublicOrManaged && public_only == Route::PublicOrWait && public_wait == Route::WaitForPublic && managed_fallback == Route::SwitchToManaged && public_retry == Route::RetryPublic && incompatible_authority == Route::PublicAuthorityConflict && incompatible_mode == Route::PublicModeConflict && explicit_managed == Route::Managed && legacy_commit == Route::LegacyCommit); // checks lifecycle_repository_preflight_rule with lifecycle_managed_repository_client::check_lifecycle_repository_preflight_rule in lifecycle_validation::repository_preflight_retains_public_and_managed_route_precedence
}

pub fn check_lifecycle_legacy_repository_rule() {
    let no_task = lifecycle_legacy_repository(false, Some("commit"), false, true);
    let retained = lifecycle_legacy_repository(true, Some("commit"), true, false);
    let existing = lifecycle_legacy_repository(true, None, true, true);
    let no_probe = lifecycle_legacy_repository(true, None, false, false);
    let fresh = lifecycle_legacy_repository(true, None, false, true);
    assert(no_task is Skip && retained == LifecycleLegacyRepository::ExistingCommit("commit") && existing is Skip && no_probe is Skip && fresh is Resolve); // checks lifecycle_legacy_repository_rule with lifecycle_managed_repository_client::check_lifecycle_legacy_repository_rule in lifecycle_validation::legacy_repository_retains_commit_without_a_probe
}

pub fn check_lifecycle_managed_repository_enabled_rule() {
    let retained = lifecycle_managed_repository_enabled(true, Some(false));
    let opted_in = lifecycle_managed_repository_enabled(false, Some(true));
    let absent = lifecycle_managed_repository_enabled(false, None);
    let disabled = lifecycle_managed_repository_enabled(false, Some(false));
    assert(retained && opted_in && !absent && !disabled); // checks lifecycle_managed_repository_enabled_rule with lifecycle_managed_repository_client::check_lifecycle_managed_repository_enabled_rule in lifecycle_validation::managed_repository_pin_bypasses_new_pin_feature_gate
}


pub fn check_lifecycle_normalized_commit_rule() {
    let uppercase = [b'F'; 40];
    let extended = [b'B'; 64];
    let bad = [b'G'; 40];
    let short = [b'7'; 39];

    proof {
        assert(forall|j: int| 0 <= j < uppercase@.len() ==> #[trigger] uppercase@[j] == b'F');
        assert(forall|j: int| 0 <= j < extended@.len() ==> #[trigger] extended@[j] == b'B');
        assert(bad@[0] == b'G');
    }
    let conventional = lifecycle_normalized_commit(&uppercase);
    let other_width = lifecycle_normalized_commit(&extended);
    let invalid = lifecycle_normalized_commit(&bad);
    let too_short = lifecycle_normalized_commit(&short);
    assert(conventional.is_some() && conventional.unwrap()@.len() == 40 && conventional.unwrap()@[39] == b'f' && other_width.is_some() && other_width.unwrap()@.len() == 64 && other_width.unwrap()@[63] == b'b' && invalid.is_none() && too_short.is_none()); // checks lifecycle_normalized_commit_rule with lifecycle_managed_repository_client::check_lifecycle_normalized_commit_rule in lifecycle_validation::managed_repository_normalizes_only_valid_object_ids
}


pub fn check_lifecycle_managed_repository_response_rule() {
    use LifecycleRepositoryObservation as Seen;
    use LifecycleRepositoryResponse as Reply;

    let proof = LifecycleRepositoryProof {
        commit: "commit", connection: "connection", repository: "owner/repository",
    };
    let repair = LifecycleRepositoryRepair {
        connection: "selected", required_scope: "repo", manage_url: "manage",
    };
    let verified = lifecycle_managed_repository_response(Seen::Verified(proof));
    let scoped = lifecycle_managed_repository_response(Seen::ScopeSatisfied);
    let missing = lifecycle_managed_repository_response(Seen::MissingConnection);
    let unavailable = lifecycle_managed_repository_response(Seen::VerificationUnavailable);
    let insufficient = lifecycle_managed_repository_response(Seen::InsufficientScope(repair));
    let no_repository = lifecycle_managed_repository_response(Seen::RepositoryUnavailable);
    let no_reference = lifecycle_managed_repository_response(Seen::ReferenceUnavailable);
    assert(verified == Reply::Publish(proof) && scoped == Reply::VerificationUnavailable && missing == Reply::MissingConnection && unavailable == Reply::VerificationUnavailable && insufficient == Reply::Repair(repair) && no_repository == Reply::RepositoryUnavailable && no_reference == Reply::ReferenceUnavailable); // checks lifecycle_managed_repository_response_rule with lifecycle_managed_repository_client::check_lifecycle_managed_repository_response_rule in lifecycle_validation::managed_repository_provider_preserves_verified_and_repair_payloads
}

pub fn check_lifecycle_legacy_repository_response_rule() {
    use LifecycleAuthoringResolution as Seen;
    use LifecycleAuthoringRefusal as Refusal;
    let short = [b'f'; 39];
    let valid = [b'F'; 40];
    proof {
        assert(forall|j: int| 0 <= j < valid@.len() ==> #[trigger] valid@[j] == b'F');
    }
    let repository = lifecycle_legacy_repository_response(Seen::RepositoryNotFound);
    let reference = lifecycle_legacy_repository_response(Seen::ReferenceNotFound);
    let timeout = lifecycle_legacy_repository_response(Seen::TimedOut);
    let authorization = lifecycle_legacy_repository_response(Seen::SkillsAuthorizationRequired);
    let malformed = lifecycle_legacy_repository_response(Seen::Resolved(&short));
    let accepted = lifecycle_legacy_repository_response(Seen::Resolved(&valid));
    assert(repository == Err(Refusal::RepositoryUnavailable) && reference == Err(Refusal::ReferenceUnavailable) && timeout == Err(Refusal::VerificationUnavailable) && authorization == Err(Refusal::VerificationUnavailable) && malformed == Err(Refusal::VerificationUnavailable) && accepted is Ok && (accepted->Ok_0)@[39] == b'f'); // checks lifecycle_legacy_repository_response_rule with lifecycle_managed_repository_client::check_lifecycle_legacy_repository_response_rule in lifecycle_validation::legacy_repository_provider_dispositions_are_exact
}


use vstd::string::StringSliceAdditionalSpecFns;

pub fn check_lifecycle_managed_repository_publication_rule(commit: &str, empty: &str)
    requires
        commit.spec_bytes().len() == 40,
        forall|j: int| 0 <= j < 40 ==> #[trigger] commit.spec_bytes()[j] == b'F',
        empty.spec_bytes().len() == 0,
{
    let proof = LifecycleRepositoryProof {
        commit,
        connection: "new connection", repository: "new repo",
    };
    let old = LifecycleRepositoryConnection { connection: "old connection", repository: "old repo" };
    let fresh = lifecycle_managed_repository_publication(proof, None, false, true);
    let retained = lifecycle_managed_repository_publication(proof, Some(old), true, true);
    let malformed = lifecycle_managed_repository_publication(LifecycleRepositoryProof { commit: empty, ..proof }, None, false, false);
    assert(fresh.is_some() && fresh.unwrap().binding == LifecycleRepositoryPinAction::Record(LifecycleRepositoryConnection { connection: proof.connection, repository: proof.repository }) && fresh.unwrap().setup == LifecycleRepositorySetup::RepositoryAndDesktopReady && fresh.unwrap().commit@[0] == b'f' && retained.is_some() && retained.unwrap().binding == LifecycleRepositoryPinAction::Keep(old) && retained.unwrap().setup == LifecycleRepositorySetup::OriginalTask && malformed.is_none()); // checks lifecycle_managed_repository_publication_rule with lifecycle_managed_repository_client::check_lifecycle_managed_repository_publication_rule in lifecycle_validation::managed_repository_publication_orders_pin_before_apply
}


pub fn check_lifecycle_repository_profile_adds_github_rule() {
    let scopes = ["other", "api-github"];
    let scopes = &scopes[..];
    proof {
        assert(scopes@.len() == 2 && scopes@[1] == "api-github");
        assert(exists|j: int| 0 <= j < scopes@.len() && (#[trigger] scopes@[j])@ == "api-github"@) by {
            assert(scopes@[1]@ == "api-github"@);
        }
    }
    let absent = lifecycle_repository_profile_adds_github(&[]);
    let later = lifecycle_repository_profile_adds_github(scopes);
    assert(absent && !later); // checks lifecycle_repository_profile_adds_github_rule with lifecycle_managed_repository_client::check_lifecycle_repository_profile_adds_github_rule in lifecycle_validation::repository_repair_keeps_existing_github_scope
}

pub fn check_lifecycle_repository_connection_action_rule() {
    use LifecycleRepositoryConnectionAction as Action;
    use LifecycleRepositoryConnectionObservation as Seen;
    let allowed = lifecycle_repository_connection_action(Seen::Successful);
    let connection = lifecycle_repository_connection_action(Seen::MissingConnections);
    let credential = lifecycle_repository_connection_action(Seen::MissingCredentialSetup);
    let refusal = lifecycle_repository_connection_action(Seen::OtherFailure);
    assert(allowed == Action::Continue && connection == Action::OfferRepair && credential == Action::OfferRepair && refusal == Action::Refuse); // checks lifecycle_repository_connection_action_rule with lifecycle_managed_repository_client::check_lifecycle_repository_connection_action_rule in lifecycle_validation::repository_connection_repair_requires_original_error
}


pub fn check_lifecycle_repository_requirement_rule() {
    use cma_sandbox_ops::credential_material_rules::RepositoryRequirement::*;
    let default = lifecycle_repository_requirement(None);
    let requested_read = lifecycle_repository_requirement(Some(PrivateRepositoryRead));
    let requested_write = lifecycle_repository_requirement(Some(PublicRepositoryWrite));
    assert(default is PrivateRepositoryRead && requested_read is PrivateRepositoryRead && requested_write is PublicRepositoryWrite); // checks lifecycle_repository_requirement_rule with lifecycle_managed_repository_client::check_lifecycle_repository_requirement_rule in lifecycle_validation::managed_repository_defaults_only_an_omitted_requirement
}


pub fn check_lifecycle_managed_verification_rule(owner: &str, foreign: &str, url: &str, commit: &str, image: &str, selected: &str)
    requires owner@ != foreign@
{
    use cma_sandbox_ops::credential_material_rules::RepositoryRequirement::PrivateRepositoryRead;
    use LifecycleManagedVerification as Reply;
    let request = LifecycleManagedRepositoryRequest {
        owner, repository: url, requirement: PrivateRepositoryRead,
        connection: None, commit: Some(commit),
    };
    let pin = LifecycleManagedRepositoryPin {
        owner, repository: url, requirement: PrivateRepositoryRead,
        service: "api-github", connection: selected, commit,
    };
    let wrong = LifecycleManagedCredential { pin: LifecycleManagedRepositoryPin { owner: foreign, ..pin }, image };
    let valid = LifecycleManagedCredential { pin, image };
    let images = [image];
    let roster = &images[..];
    proof {
        assert(roster@.len() == 1 && roster@[0] == image);
        assert(exists|i: int| 0 <= i < roster@.len() && (#[trigger] roster@[i])@ == image@) by {
            assert(roster@[0]@ == image@);
        }
    }
    let invalid = lifecycle_managed_verification(request, Some(wrong), None, None);
    let unavailable = lifecycle_managed_verification(request, Some(valid), None, None);
    let unsupported = lifecycle_managed_verification(request, Some(valid), Some((image, &[])), None);
    let admitted = lifecycle_managed_verification(request, Some(valid), Some((image, roster)), None);
    let fresh = lifecycle_managed_verification(request, None, Some((image, roster)), None);
    assert(invalid == Reply::AuthorityConflict && unavailable == Reply::VerificationUnavailable && unsupported == Reply::RuntimeUnsupported && admitted == (Reply::Observe { image, selected_connection: Some(selected) }) && fresh == (Reply::Observe { image, selected_connection: None })); // checks lifecycle_managed_verification_rule with lifecycle_managed_repository_client::check_lifecycle_managed_verification_rule in lifecycle_validation::managed_repository_broker_reads_only_admitted_authority
}

}
