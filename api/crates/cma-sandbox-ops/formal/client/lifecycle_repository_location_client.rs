use cma_sandbox_ops::lifecycle_repository_location_rules::{
    lifecycle_repository_location, LifecycleRepository, LifecycleRepositoryLocation::*,
};
use cma_sandbox_ops::lifecycle_setup_rules::SetupBehavior;
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_repository_location_rule(url: &str, commit: &str, operation: &str) {
    let repo = LifecycleRepository { url, reference: Some(commit), connection: Some("link"), operation_present: false };
    let actual = lifecycle_repository_location(SetupBehavior::PublicRepository, Some(repo), true, operation);
    let missing = lifecycle_repository_location(SetupBehavior::PublicRepository, None, true, operation);
    let missing_commit = lifecycle_repository_location(
        SetupBehavior::PublicRepository, Some(LifecycleRepository { reference: None, ..repo }), true, operation,
    );
    let connected = lifecycle_repository_location(
        SetupBehavior::Legacy, Some(LifecycleRepository { operation_present: true, ..repo }), false, operation,
    );
    let legacy = lifecycle_repository_location(SetupBehavior::Legacy, Some(repo), false, operation);
    let directory = lifecycle_repository_location(SetupBehavior::ManagedRepository, Some(repo), false, operation);
    let ghost exact = (match actual {
        PublicSnapshot { url: seen_url, commit: seen_commit, operation_id } =>
            seen_url@ == url@ && seen_commit@ == commit@ && operation_id@ == operation@,
        _ => false,
    }) && missing is Unavailable && missing_commit is Unavailable
        && (match connected {
            ConnectedSnapshot { url: seen, reference, connection } =>
                seen@ == url@ && reference == Some(commit) && connection == Some("link"),
            _ => false,
        })
        && (match legacy {
            LegacyRepository { url: seen, reference } => seen@ == url@ && reference == Some(commit),
            _ => false,
        })
        && (match directory { Directory(name) => name@ == "workspace"@, _ => false });
    assert(exact); // checks lifecycle_repository_location_rule with lifecycle_repository_location_client::check_lifecycle_repository_location_rule in lifecycle_validation::repository_location_keeps_the_original_source_and_identity
}

}
