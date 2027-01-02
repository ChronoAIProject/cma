use cma_sandbox_ops::credential_checks::{
    credential_connection, credential_digest_shape, credential_source, BindingShape, ConnectionAction, ConnectionInputs,
    InitialConnection, SourceAction, SourceAuthority, SourceObservations,
};
use cma_sandbox_ops::credential_replay::MaterialSource;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_credential_source(original: &str, provider_id: &str, different: &str)
    requires
        credential_digest_shape(original.spec_bytes()),
        provider_id.spec_bytes() == seq![112u8, 114u8, 111u8, 118u8, 105u8, 100u8, 101u8, 100u8, 45u8]
            + original.spec_bytes(),
        different.spec_bytes() != original.spec_bytes(),
{
    proof {
        reveal_strlit("");
        reveal_strlit("expiry");
        reveal_strlit("bound");
        reveal_strlit("endpoint");
        assert(provider_id.spec_bytes().skip(9) == original.spec_bytes());
        assert(seq![112u8, 114u8, 111u8, 118u8, 105u8, 100u8, 101u8, 100u8, 45u8].is_prefix_of(provider_id.spec_bytes()));
    }
    let supplied = SourceAuthority { provider_id, version: 1, expiry: "" };
    let managed = SourceAuthority { expiry: "expiry", ..supplied };
    let unread = SourceObservations { binding: None, valid_route: None, digest: None };
    let checked = SourceObservations { valid_route: Some(true), ..unread };
    let invalid = SourceObservations { valid_route: Some(false), ..unread };
    let binding = MaterialSource::Binding { id: "bound", tool_endpoint: Some("endpoint") };
    let provided = MaterialSource::Provided { key_sha256: original };
    let bound = SourceObservations {
        binding: Some(BindingShape { valid_id: true, endpoint: Some(Some((8, false, false))) }),
        ..unread
    };
    let bad_binding = SourceObservations {
        binding: Some(BindingShape { valid_id: true, endpoint: Some(Some((8, true, false))) }),
        ..unread
    };
    let accepted_hash = SourceObservations { digest: Some(original), ..bound };
    let other_hash = SourceObservations { digest: Some(different), ..bound };
    let managed_ok = credential_source(MaterialSource::Managed, managed, false, unread);
    let managed_no_expiry = credential_source(MaterialSource::Managed, supplied, true, checked);
    let managed_need_route = credential_source(MaterialSource::Managed, managed, true, unread);
    let bad_route = credential_source(MaterialSource::Managed, managed, true, invalid);
    let read_binding = credential_source(binding, supplied, false, unread);
    let read_endpoint = credential_source(binding, supplied, false, SourceObservations {
        binding: Some(BindingShape { valid_id: true, endpoint: None }), ..unread
    });
    let malformed = credential_source(binding, supplied, false, bad_binding);
    let read_digest = credential_source(binding, supplied, false, bound);
    let exact_binding = credential_source(binding, supplied, false, accepted_hash);
    let other_binding = credential_source(binding, supplied, false, other_hash);
    let exact_provided = credential_source(provided, supplied, false, accepted_hash);
    let other_provided = credential_source(provided, supplied, false, other_hash);
    let routed_provided = credential_source(provided, supplied, true, accepted_hash);
    let other_version = credential_source(provided, SourceAuthority { version: 2, ..supplied }, false, accepted_hash);
    assert(managed_ok is Accept && managed_no_expiry is Refuse && managed_need_route is ValidateRoute && bad_route is Refuse && (read_binding matches SourceAction::ReadBindingId(id) && id@ == "bound"@) && (read_endpoint matches SourceAction::ReadBindingEndpoint(Some(endpoint)) && endpoint@ == "endpoint"@) && malformed is Refuse && read_digest is DigestValue && exact_binding is Accept && other_binding is Refuse && exact_provided is Accept && other_provided is Refuse && routed_provided is Refuse && other_version is Refuse); // checks credential_source_result with credential_checks_client::check_credential_source in credential_checks_cases::supplied_digest_challenges_the_complete_authority
}

pub fn check_credential_connection() {
    proof {
        reveal_strlit("github");
        reveal_strlit("another");
        reveal_strlit("connection");
        reveal_strlit("other id");
        reveal_strlit("owner/repo");
        reveal_strlit("owner/other");
    }
    let initial = InitialConnection {
        service: "github", id: "connection", repository: "owner/repo", public_write: false,
    };
    let legacy = ConnectionInputs { github: "github", revised: None, initial: Some(initial), route_id: Some("connection") };
    let cleared = ConnectionInputs { revised: Some(None), ..legacy };
    let revised = ConnectionInputs { revised: Some(Some(("github", "other id"))), route_id: Some("other id"), ..legacy };
    let no_connection = credential_connection(ConnectionInputs { route_id: None, ..cleared }, None, None);
    let removed = credential_connection(cleared, Some(true), Some(Some(("owner/repo", false))));
    let missing = credential_connection(ConnectionInputs { route_id: None, ..legacy }, None, None);
    let wrong_service = credential_connection(ConnectionInputs { revised: Some(Some(("another", "connection"))), ..legacy }, Some(true), None);
    let wrong_id = credential_connection(ConnectionInputs { route_id: Some("other id"), ..legacy }, Some(true), None);
    let pending = credential_connection(legacy, None, Some(Some(("owner/repo", false))));
    let bad_route = credential_connection(legacy, Some(false), Some(Some(("owner/repo", false))));
    let read_repository = credential_connection(legacy, Some(true), None);
    let exact = credential_connection(legacy, Some(true), Some(Some(("owner/repo", false))));
    let wrong_repo = credential_connection(legacy, Some(true), Some(Some(("owner/other", false))));
    let wrong_access = credential_connection(legacy, Some(true), Some(Some(("owner/repo", true))));
    let missing_repository = credential_connection(legacy, Some(true), Some(None));
    let new_selection = credential_connection(revised, Some(true), Some(None));
    let obsolete_repository = credential_connection(revised, Some(true), Some(Some(("owner/repo", false))));
    assert(no_connection is Accept && removed is Refuse && missing is Refuse && wrong_service is Refuse && wrong_id is Refuse && pending is ValidateRoute && bad_route is Refuse && read_repository is ReadRepository && exact is Accept && wrong_repo is Refuse && wrong_access is Refuse && missing_repository is Refuse && new_selection is Accept && obsolete_repository is Refuse); // checks credential_connection_result with credential_checks_client::check_credential_connection in credential_checks_cases::selected_connection_and_repository_both_match
}

}
