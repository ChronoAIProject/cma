use cma_conversation_service::relay_public_access_policy::{
    relay_browser_match_order, relay_browser_matches, relay_browser_query_key, relay_browser_read,
    relay_public_entry, relay_public_refusal_code, relay_public_route, RelayPublicEntryRefusal,
    RelayPublicOperation, RelayPublicRefusal, RelayPublicRoute,
};
use cma_types::resource_access::ResourceCapability;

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
