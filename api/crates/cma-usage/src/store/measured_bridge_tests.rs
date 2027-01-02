use super::*;
use serde::Deserialize;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Resource {
    runtime_id: Option<String>,
    runtime_generation: Option<u64>,
    home_id: Option<String>,
    home_generation: Option<String>,
}

impl BridgeResourceRecord for Resource {
    fn bridge_fields(&self) -> BridgeResource<'_> {
        BridgeResource {
            runtime_id: self.runtime_id.as_ref(),
            runtime_generation: self.runtime_generation,
            home_id: self.home_id.as_ref(),
            home_generation: self.home_generation.as_ref(),
        }
    }
}

fn home_binding() -> Binding {
    serde_json::from_value(serde_json::json!({
        "id":"binding","schema_version":1,"revision":4,"deployment":"deployment","cluster":"cluster",
        "namespace":"ns","native_sandbox_uid":"native","claim_uid":"claim","sandbox_id":"sandbox",
        "owner_subject":"subject","pod_name":null,"pod_uid":null,"runtime_container_id":null,
        "restart_count":null,"runtime_generation":null,"pvc_name":"pvc","pvc_uid":"volume","kind":"home",
        "cpu_limit_cores":null,"memory_limit_bytes":null,"valid_from":110,"valid_until":null,
        "observed_at":160,"proof_version":1,"proof_status":"verified"
    })).unwrap()
}

#[test]
fn measured_bridge_admits_only_the_bound_parent() {
    let volume = String::from("volume");
    let parent = BridgeParent {
        sandbox: "sandbox",
        owner: "subject",
        resource: BridgeResource {
            runtime_id: None,
            runtime_generation: Some(4),
            home_id: None,
            home_generation: Some(&volume),
        },
    };
    let mut binding = BridgeBinding {
        sandbox: "sandbox",
        owner: "subject",
        volume_uid: "volume",
        runtime_generation: Some(4),
        compute: true,
    };
    assert!(bridge_parent_allows(&parent, &binding));
    binding.owner = "foreign";
    assert!(!bridge_parent_allows(&parent, &binding));
    binding.owner = "subject";
    binding.runtime_generation = Some(5);
    assert!(!bridge_parent_allows(&parent, &binding));
    binding.compute = false;
    assert!(bridge_parent_allows(&parent, &binding));
}

#[test]
fn measured_bridge_preserves_gap_and_generation() {
    use crate::store::usage_reports::decode;

    let mut binding = home_binding();
    let prefix = "binding/binding/";
    let resource = Resource {
        home_id: Some("home".into()),
        home_generation: Some("volume".into()),
        runtime_generation: Some(4),
        ..Resource::default()
    };
    let (first_id, first) =
        prepare_bridge_write(&binding, resource.clone(), 100, None, prefix).unwrap();
    assert_eq!(first_id, keys::id("binding/binding/0000000000000064"));
    let mut previous: BindingProof<Resource> = decode(&first).unwrap();
    previous.verified_until = 160;
    let mut next_resource = resource.clone();
    next_resource.runtime_generation = Some(5);
    let (adjacent_id, adjacent) = prepare_bridge_write(
        &binding,
        next_resource.clone(),
        250,
        Some(&previous),
        prefix,
    )
    .unwrap();
    assert_eq!(adjacent_id, first_id);
    let row: BindingProof<Resource> = decode(&adjacent).unwrap();
    assert_eq!((row.verified_from, row.verified_until), (100, 250));
    let (distant_id, _) =
        prepare_bridge_write(&binding, resource.clone(), 251, Some(&previous), prefix).unwrap();
    assert_eq!(distant_id, keys::id("binding/binding/00000000000000fb"));
    assert!(matches!(
        prepare_bridge_write(&binding, resource.clone(), 159, Some(&previous), prefix),
        Err(BridgeError::Unavailable)
    ));
    binding.kind = BindingKind::Compute;
    previous.binding.kind = BindingKind::Compute;
    assert!(matches!(
        prepare_bridge_write(&binding, next_resource, 250, Some(&previous), prefix),
        Err(BridgeError::Unavailable)
    ));
    binding.owner_subject = "foreign".into();
    assert!(matches!(
        prepare_bridge_write(&binding, resource, 250, Some(&previous), prefix),
        Err(BridgeError::Unavailable)
    ));
}
