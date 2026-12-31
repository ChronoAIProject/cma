use cma_documents::deliverable_runtime_authority::*;

#[test]
fn runtime_requester_recheck_preserves_identity_and_creation() {
    let runtime = DeliverableRuntimeBinding {
        boot_id: Some("boot"),
        runtime_id: "runtime",
        runtime_version: "version",
        provision_generation: Some(1),
        bound_at: "binding",
    };
    let requester = RuntimeRequesterView {
        agent: "agent",
        owner: "owner",
        sandbox: "sandbox",
        conversation: "conversation",
        runtime,
    };
    let other = RuntimeRequesterView { owner: "other", ..requester };
    assert!(runtime_requester_matches(requester, requester, || true));
    assert!(!runtime_requester_matches(requester, requester, || false));
    assert!(!runtime_requester_matches(requester, other, || {
        panic!("creation comparison for a changed owner")
    }));
}

#[test]
fn runtime_deliverable_admits_only_files_and_artifacts() {
    assert!(matches!(
        runtime_deliverable_route(RuntimeDeliverable::File("report.txt")),
        Some(RuntimeDeliverableRoute::File("report.txt"))
    ));
    assert!(matches!(
        runtime_deliverable_route(RuntimeDeliverable::Artifact("art_a")),
        Some(RuntimeDeliverableRoute::Artifact("art_a"))
    ));
    assert!(runtime_deliverable_route::<&str>(RuntimeDeliverable::Document).is_none());
}

#[test]
fn runtime_deliverable_routes_the_raw_resource_before_authentication() {
    use cma_documents::deliverable_reference::DeliverableResource;
    use cma_documents::deliverable_runtime_authority::{
        observed_runtime_deliverable, RuntimeDeliverableRoute,
    };

    let file = DeliverableResource::LiveFile {
        path: "notes.md".into(),
    };
    let artifact = DeliverableResource::AgentArtifact {
        id: "notes.md".into(),
    };
    let document = DeliverableResource::Document {
        id: "notes.md".into(),
        revision: 1,
    };
    assert!(
        matches!(observed_runtime_deliverable(file), Some(RuntimeDeliverableRoute::File(path)) if path == "notes.md")
    );
    assert!(
        matches!(observed_runtime_deliverable(artifact), Some(RuntimeDeliverableRoute::Artifact(id)) if id == "notes.md")
    );
    assert!(observed_runtime_deliverable(document).is_none());
}
