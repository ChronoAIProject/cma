use std::collections::BTreeMap;

use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_adapter::{
    hosted_provider_identity::{
        creator_inventory, matching_sandbox, provider_inventory, select_adoption,
        ProviderAdoptionRefusal, ProviderIdentity, ProviderInventoryRefusal,
        CONTROL_PLANE_METADATA, SANDBOX_METADATA,
    },
    hosted_provider_identity_policy::*,
    provider_model::{ProviderSandbox, ProviderSandboxRequest, ProviderSandboxStatus},
};
use cma_sandbox_contract::runtime::{RuntimeLifecycle, RuntimeObservation};
use serde_json::json;

fn identity(sandbox_id: &str, generation: u64) -> ProviderIdentity {
    ProviderIdentity {
        sandbox_id: sandbox_id.to_owned(),
        generation,
        image_sha256: "image".to_owned(),
        spec_fingerprint: "spec".to_owned(),
        runtime_contract: "contract".to_owned(),
    }
}

fn decode(metadata: &BTreeMap<String, String>) -> Result<ProviderIdentity, &'static str> {
    let sandbox = metadata.get(SANDBOX_METADATA).ok_or("missing sandbox")?;
    let generation = metadata.get("generation").ok_or("missing generation")?;
    Ok(identity(
        sandbox,
        generation.parse().map_err(|_| "bad generation")?,
    ))
}

fn sandbox(handle: &str, name: &str, generation: u64, creator: &str) -> ProviderSandbox {
    ProviderSandbox {
        id: handle.to_owned(),
        status: Some(ProviderSandboxStatus {
            state: "running".to_owned(),
            reason: None,
        }),
        metadata: BTreeMap::from([
            (SANDBOX_METADATA.to_owned(), name.to_owned()),
            (CONTROL_PLANE_METADATA.to_owned(), creator.to_owned()),
            ("generation".to_owned(), generation.to_string()),
        ]),
    }
}

#[test]
fn provider_candidate_decodes_only_scoped_rows_and_refuses_duplicates() {
    let request: ProviderSandboxRequest = serde_json::from_value(json!({
        "image": {"uri": "fixture"}, "entrypoint": [], "env": {}, "resourceLimits": {},
        "timeout": null, "metadata": { "cma/control-plane": "local", "cma/sandbox": "sandbox", "generation": "2" },
    })).unwrap();
    let requested = |request: &ProviderSandboxRequest| decode(&request.metadata);
    let mut foreign = sandbox("foreign", "sandbox", 2, "other");
    foreign.metadata.remove("generation");
    let mut other_sandbox = sandbox("other-sandbox", "different", 2, "local");
    other_sandbox.metadata.remove("generation");
    let target = sandbox("target", "sandbox", 2, "local");
    let older = sandbox("older", "sandbox", 1, "local");
    assert_eq!(
        matching_sandbox(
            &request,
            vec![foreign.clone(), other_sandbox, older, target.clone()],
            requested,
            decode
        )
        .ok()
        .flatten(),
        Some(target.clone())
    );
    let inventory = creator_inventory("local", vec![foreign, target.clone()], decode)
        .ok()
        .unwrap();
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].handle.as_str(), "target");
    let mut malformed = target.clone();
    malformed.metadata.remove("generation");
    assert!(matches!(
        matching_sandbox(&request, vec![malformed, target.clone()], requested, decode),
        Err(ProviderInventoryRefusal::Metadata("missing generation"))
    ));
    assert!(matches!(
        matching_sandbox(&request, vec![target.clone(), target], requested, decode),
        Err(ProviderInventoryRefusal::Identity)
    ));
    assert!(provider_labels_match(None, None));
    assert!(!provider_labels_match(None, Some("local")));
    assert!(!provider_scope_matches(
        None,
        "sandbox",
        Some("local"),
        Some("local")
    ));
    assert!(!provider_generations_match(1, 2));
    assert!(provider_candidate_count_allowed(1));
    assert!(!provider_candidate_count_allowed(2));
}

fn observation(
    handle: &str,
    observed: ProviderIdentity,
    state: &str,
) -> RuntimeObservation<RuntimeHandle> {
    RuntimeObservation {
        sandbox_id: observed.sandbox_id,
        generation: observed.generation,
        handle: RuntimeHandle::new(handle),
        image_sha256: observed.image_sha256,
        spec_fingerprint: observed.spec_fingerprint,
        runtime_contract: observed.runtime_contract,
        lifecycle: RuntimeLifecycle {
            state: state.to_owned(),
            reason: None,
        },
    }
}

#[test]
fn provider_adoption_refuses_identity_before_lifecycle() {
    let expected = identity("sandbox", 2);
    let handle = RuntimeHandle::new("target");
    assert!(matches!(
        select_adoption(
            &handle,
            &expected,
            vec![observation("other", expected.clone(), "running")]
        ),
        Ok(None)
    ));
    let mut wrong = expected.clone();
    wrong.runtime_contract = "different".to_owned();
    assert!(matches!(
        select_adoption(
            &handle,
            &expected,
            vec![
                observation("target", wrong, "pending"),
                observation("target", expected.clone(), "running"),
            ]
        ),
        Err(ProviderAdoptionRefusal::Identity)
    ));
    assert!(matches!(
        select_adoption(
            &handle,
            &expected,
            vec![observation("target", expected.clone(), "pending")]
        ),
        Err(ProviderAdoptionRefusal::NotRunning)
    ));
    assert!(matches!(
        select_adoption(
            &handle,
            &expected,
            vec![observation("target", expected.clone(), "RuNning")]
        ),
        Ok(Some(_))
    ));
}

#[test]
fn provider_inventory_checks_distinctness_and_lifecycle_order() {
    let first = sandbox("first", "a", 1, "local");
    let mut second = sandbox("second", "b", 2, "local");
    second.status.as_mut().unwrap().state = " ".to_owned();
    let inventory = provider_inventory(vec![second, first.clone()], decode)
        .ok()
        .unwrap();
    assert_eq!(inventory[0].handle.as_str(), "first");
    assert_eq!(inventory[1].handle.as_str(), "second");
    assert_eq!(inventory[1].lifecycle.state, "unknown");

    let mut duplicate = first.clone();
    duplicate.status.as_mut().unwrap().reason = Some("bad\0reason".into());
    assert!(matches!(
        provider_inventory(vec![first.clone(), duplicate.clone()], decode),
        Err(ProviderInventoryRefusal::Identity)
    ));
    duplicate.id = "different".to_owned();
    assert!(matches!(
        provider_inventory(vec![first.clone(), duplicate.clone()], decode),
        Err(ProviderInventoryRefusal::Identity)
    ));
    assert!(matches!(
        provider_inventory(vec![duplicate], decode),
        Err(ProviderInventoryRefusal::Lifecycle)
    ));
    for (bytes, chars, accepted) in [(128, 1024, true), (129, 1024, false), (128, 1025, false)] {
        let mut row = first.clone();
        row.status = Some(ProviderSandboxStatus {
            state: "s".repeat(bytes),
            reason: Some("é".repeat(chars)),
        });
        assert_eq!(provider_inventory(vec![row], decode).is_ok(), accepted);
    }
    for (c, allowed) in [
        ('\t', true),
        ('\n', true),
        ('\r', false),
        ('\u{9f}', false),
        ('\u{a0}', true),
    ] {
        let mut row = first.clone();
        row.status.as_mut().unwrap().reason = Some(c.to_string());
        assert_eq!(provider_inventory(vec![row], decode).is_ok(), allowed);
    }
    for (state, allowed) in [
        ("ready\t", false),
        ("ready\u{7f}", false),
        ("ready\u{a0}", true),
    ] {
        let mut row = first.clone();
        row.status.as_mut().unwrap().state = state.to_owned();
        assert_eq!(provider_inventory(vec![row], decode).is_ok(), allowed);
    }
    assert!(!provider_inventory_row_unique(false, Some(true)));
    assert!(!provider_inventory_row_unique(true, None));
}
