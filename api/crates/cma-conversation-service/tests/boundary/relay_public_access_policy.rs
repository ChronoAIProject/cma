use cma_conversation_service::relay_public_access_policy::{
    relay_access_failure, relay_browser_match_order, relay_browser_matches,
    relay_browser_query_key, relay_browser_read, relay_file_purpose, relay_mutation_principal,
    relay_public_action, relay_public_entry, relay_public_refusal_code, relay_public_route,
    relay_read_failure, relay_wrapped_access_failure, RelayAccessFailure, RelayAccessStoreFailure,
    RelayPublicAction, RelayPublicEntryRefusal, RelayPublicFailure, RelayPublicNonFile,
    RelayPublicOperation, RelayPublicRefusal, RelayPublicRoute, RelayReadFailure,
};
use cma_types::resource_access::{AccessError, AccessPurpose, MembershipError, ResourceCapability};

#[test]
fn preserves_the_literal_problem_code_for_each_status() {
    for (status, code) in [
        (400, "invalid_resource_operation"),
        (401, "authentication_required"),
        (403, "resource_forbidden"),
        (404, "resource_not_found"),
        (405, "method_not_allowed"),
        (409, "resource_access_changed"),
        (429, "share_capacity"),
        (503, "resource_access_unavailable"),
        (418, "resource_access_unavailable"),
    ] {
        assert_eq!(relay_public_refusal_code(status), code);
    }
}

#[test]
fn keeps_the_exact_route_capability_and_refusal_order() {
    use RelayPublicOperation::*;
    use RelayPublicRoute::*;
    use ResourceCapability::*;

    for (method, name, route) in [
        ("PATCH", "preferences", Operation(Preferences)),
        ("PATCH", "settings", Operation(Settings)),
        ("GET", "models", Operation(Models)),
        ("HEAD", "skills", Operation(Skills)),
        ("POST", "skills", Operation(Skills)),
        ("POST", "recover-worktree", Operation(Recovery)),
        ("POST", "attachments", Operation(Attachment)),
        ("HEAD", "environment", Operation(Files(ViewDetails, false))),
        ("GET", "files/tree", Operation(Files(ViewFiles, false))),
        ("HEAD", "files/content", Operation(Files(ViewFiles, false))),
        ("GET", "files/download", Operation(Files(ViewFiles, false))),
        ("POST", "files", Operation(Files(OperateAgent, true))),
        ("DELETE", "files", Operation(Files(OperateAgent, true))),
        ("POST", "files/rename", Operation(Files(OperateAgent, true))),
        ("DELETE", "browser", Operation(Files(ViewHistory, false))),
        ("PUT", "browser", Operation(Files(ManageSharing, true))),
        (
            "POST",
            "browser/control",
            Operation(Files(ManageSharing, true)),
        ),
        ("HEAD", "browser/control", BrowserControlRead),
    ] {
        assert_eq!(relay_public_route(method, Some(name)), Ok(route));
    }
    assert_eq!(
        relay_public_route("DELETE", None),
        Err(RelayPublicRefusal::MissingAgentRoute)
    );
    for (method, name) in [
        ("GET", ""),
        ("POST", "files/download"),
        ("DELETE", "files/rename"),
        ("GET", "browser/control/extra"),
    ] {
        assert_eq!(
            relay_public_route(method, Some(name)),
            Err(RelayPublicRefusal::UnsupportedOperation)
        );
    }
}

#[test]
fn keeps_the_exact_browser_read_authority() {
    assert!(relay_browser_query_key("operation_id"));
    assert!(!relay_browser_query_key("operation"));
    assert!(!relay_browser_query_key("Operation_id"));
    assert_eq!(
        relay_browser_read(false),
        RelayPublicOperation::Files(ResourceCapability::ViewHistory, false)
    );
    assert_eq!(
        relay_browser_read(true),
        RelayPublicOperation::Files(ResourceCapability::ManageSharing, false)
    );
}

#[test]
fn keeps_the_exact_entry_and_unavailable_precedence() {
    assert_eq!(
        relay_public_entry(None::<&str>, None::<u32>),
        Err(RelayPublicEntryRefusal::Unavailable)
    );
    assert_eq!(
        relay_public_entry(None::<&str>, Some(17)),
        Err(RelayPublicEntryRefusal::Unavailable)
    );
    assert_eq!(
        relay_public_entry(Some("original port"), None::<u32>),
        Err(RelayPublicEntryRefusal::MissingRequester)
    );
    assert_eq!(
        relay_public_entry(Some("original port"), Some(17)),
        Ok(("original port", 17))
    );
}

#[test]
fn keeps_the_first_mismatched_browser_proof() {
    assert!(relay_browser_matches(None));
    assert!(relay_browser_matches(Some(true)));
    assert!(!relay_browser_matches(Some(false)));
    assert!(!relay_browser_match_order(Some(false), || panic!(
        "a mismatched browser proof refuses first"
    )));
    assert!(!relay_browser_match_order(None, || Some(false)));
    assert!(relay_browser_match_order(Some(true), || Some(true)));
    assert!(relay_browser_match_order(None, || None));
}

#[test]
fn keeps_the_exact_access_error_http_families() {
    use RelayAccessFailure::{
        Access, AccountDeletionInProgress, Membership, OwnerAgentSandboxMissing, Store,
    };
    use RelayAccessStoreFailure as StoreError;

    for (failure, status) in [
        (Store(StoreError::ShareRecipientUnavailable), 404),
        (Store(StoreError::NotFound), 404),
        (Access(AccessError::NotFound), 404),
        (Access(AccessError::Forbidden), 403),
        (Membership(MembershipError::NotMember), 403),
        (Access(AccessError::UnsafeInteractiveShare), 409),
        (Store(StoreError::UnsafeInteractiveShare), 409),
        (Store(StoreError::Conflict), 409),
        (Store(StoreError::IdempotencyConflict), 409),
        (Store(StoreError::Invalid), 400),
        (Store(StoreError::Capacity), 429),
        (Access(AccessError::RevalidationRequired), 503),
        (Membership(MembershipError::Unavailable), 503),
        (Membership(MembershipError::InvalidEvidence), 503),
        (OwnerAgentSandboxMissing, 503),
        (Store(StoreError::Unavailable), 503),
        (Store(StoreError::Corrupt), 503),
        (Store(StoreError::AgentSandboxAbsent), 503),
    ] {
        assert_eq!(
            relay_access_failure(failure),
            RelayPublicFailure::Status(status)
        );
    }
    assert_eq!(
        relay_access_failure(AccountDeletionInProgress),
        RelayPublicFailure::AccountDeletionInProgress
    );
}

#[test]
fn keeps_nested_and_direct_read_errors_distinct() {
    assert_eq!(
        relay_read_failure(RelayReadFailure::Access(RelayAccessFailure::Access(
            AccessError::NotFound
        ))),
        RelayPublicFailure::Status(503)
    );
    assert_eq!(
        relay_read_failure(RelayReadFailure::Access(
            RelayAccessFailure::AccountDeletionInProgress
        )),
        RelayPublicFailure::AccountDeletionInProgress
    );
    assert_eq!(
        relay_read_failure(RelayReadFailure::NotFound),
        RelayPublicFailure::Status(404)
    );
    assert_eq!(
        relay_read_failure(RelayReadFailure::Forbidden),
        RelayPublicFailure::Status(403)
    );
    assert_eq!(
        relay_read_failure(RelayReadFailure::Other),
        RelayPublicFailure::Status(503)
    );
}

#[test]
fn keeps_the_original_file_and_non_file_action() {
    use RelayPublicOperation::*;
    for (operation, action) in [
        (Preferences, RelayPublicNonFile::PreferencesOrSettings),
        (Settings, RelayPublicNonFile::PreferencesOrSettings),
        (Models, RelayPublicNonFile::Models),
        (Skills, RelayPublicNonFile::Skills),
        (Recovery, RelayPublicNonFile::Recovery),
        (Attachment, RelayPublicNonFile::Attachment),
    ] {
        assert_eq!(
            relay_public_action(operation),
            RelayPublicAction::NonFile(action)
        );
    }
    for (capability, mutation) in [
        (ResourceCapability::ViewFiles, false),
        (ResourceCapability::OperateAgent, true),
    ] {
        assert_eq!(
            relay_public_action(Files(capability, mutation)),
            RelayPublicAction::Files(capability, mutation)
        );
    }
}

#[test]
fn keeps_principal_and_mutation_time_boundaries() {
    assert!(!relay_mutation_principal(None));
    assert!(!relay_mutation_principal(Some(false)));
    assert!(relay_mutation_principal(Some(true)));
    assert!(matches!(
        relay_file_purpose::<u64>(None),
        AccessPurpose::Read
    ));
    assert!(matches!(
        relay_file_purpose(Some(17)),
        AccessPurpose::Mutation { started_at: 17 }
    ));
}

#[test]
fn keeps_wrapped_access_failure_and_default_distinct() {
    assert_eq!(
        relay_wrapped_access_failure(Some(RelayAccessFailure::Access(AccessError::Forbidden))),
        RelayPublicFailure::Status(403)
    );
    assert_eq!(
        relay_wrapped_access_failure(Some(RelayAccessFailure::AccountDeletionInProgress)),
        RelayPublicFailure::AccountDeletionInProgress
    );
    assert_eq!(
        relay_wrapped_access_failure(None),
        RelayPublicFailure::Status(503)
    );
}

#[test]
fn any_exact_browser_query_key_selects_manage_sharing() {
    use cma_conversation_service::relay_public_access_policy::relay_browser_query;
    let early = relay_browser_query(&["operation_id", "operation"]);
    let late = relay_browser_query(&["operation", "operation_id"]);
    let missing = relay_browser_query(&["operation", "Operation_ID"]);
    let empty = relay_browser_query(&[]);
    let detail = RelayPublicOperation::Files(ResourceCapability::ManageSharing, false);
    let history = RelayPublicOperation::Files(ResourceCapability::ViewHistory, false);
    assert!(early == detail && late == detail && missing == history && empty == history);
}
