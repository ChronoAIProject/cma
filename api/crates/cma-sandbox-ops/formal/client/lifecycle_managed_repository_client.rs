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

}
