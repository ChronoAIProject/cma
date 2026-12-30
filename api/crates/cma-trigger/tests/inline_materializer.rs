use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use cma_sandbox_contract::runtime::SandboxCapacity;
use cma_trigger::{
    inline_image::InlineImageResolver, inline_image_rules::InlineImageFailure,
    inline_materializer::InlineTriggerMaterializer, machine_capacity::InlineMachineCapacitySource,
    machine_capacity_rules::MachinePoolObservation,
};
use layer2_core::{
    profiles::{
        InMemoryProfileStore, PrivateProfileCreationService, ProfileCapacityBounds,
        SandboxProfileStore,
    },
    trigger_domain::{TriggerInlineTargetMaterializer, TriggerReferenceError, TriggerTarget},
    SubjectId,
};
use serde_json::json;

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Image,
    SelectedPool,
    Release,
}

#[derive(Default)]
struct Ports(Mutex<Vec<Call>>);

#[async_trait]
impl InlineImageResolver for Ports {
    async fn resolve(
        &self,
        _: Option<&str>,
        _: &str,
        _: Option<&str>,
    ) -> Result<String, InlineImageFailure> {
        self.0.lock().unwrap().push(Call::Image);
        Err(InlineImageFailure::Forbidden)
    }

    async fn resolve_retained(
        &self,
        credential: Option<&str>,
        id: &str,
        version: Option<&str>,
        _: &str,
    ) -> Result<String, InlineImageFailure> {
        self.resolve(credential, id, version).await
    }
}

#[async_trait]
impl InlineMachineCapacitySource for Ports {
    type Capacity = SandboxCapacity;

    async fn selected_pool(&self) -> MachinePoolObservation<SandboxCapacity> {
        self.0.lock().unwrap().push(Call::SelectedPool);
        MachinePoolObservation::Selected {
            immutable: true,
            capacity: SandboxCapacity {
                cpu_millis: 3_000,
                memory_mib: 4_096,
            },
        }
    }

    fn released_machine_image_is_immutable(&self) -> Option<bool> {
        self.0.lock().unwrap().push(Call::Release);
        Some(true)
    }
}

fn machine_target() -> TriggerTarget {
    serde_json::from_value(json!({
        "inline": {
            "machine_included": true,
            "agent": {
                "reasoning_effort": "high",
                "permission_mode": "guarded",
            },
        }
    }))
    .unwrap()
}

#[tokio::test]
async fn inline_materializer_preserves_preparation_and_the_machine_profile_key() {
    let store = Arc::new(InMemoryProfileStore::default());
    let profiles = PrivateProfileCreationService::new(
        store.clone(),
        ProfileCapacityBounds {
            min_cpu_millis: 100,
            max_cpu_millis: 8_000,
            min_memory_mib: 128,
            max_memory_mib: 16_384,
        },
        Arc::new([] as [String; 0]),
    );
    let ports = Arc::new(Ports::default());
    let materializer =
        InlineTriggerMaterializer::new(profiles, SandboxCapacity::default(), ports.clone())
            .with_machine_source(ports.clone());
    let owner = SubjectId::new("materializer-owner");

    let mut passthrough = machine_target();
    passthrough.inline = None;
    assert_eq!(
        materializer.materialize(&owner, &passthrough).await,
        Ok(passthrough)
    );

    let mut conflicting = machine_target();
    conflicting.inline.as_mut().unwrap().image =
        Some(serde_json::from_value(json!({"id":"fixture", "version":"v1"})).unwrap());
    assert_eq!(
        materializer.materialize(&owner, &conflicting).await,
        Err(TriggerReferenceError::Unavailable {
            field: "target.inline.image"
        })
    );

    let mut invalid = machine_target();
    invalid.inline.as_mut().unwrap().agent.model = Some(" ".into());
    assert_eq!(
        materializer.materialize(&owner, &invalid).await,
        Err(TriggerReferenceError::Unavailable {
            field: "target.inline.agent.model"
        })
    );
    assert!(ports.0.lock().unwrap().is_empty());

    conflicting.inline.as_mut().unwrap().machine_included = false;
    assert_eq!(
        materializer.materialize(&owner, &conflicting).await,
        Err(TriggerReferenceError::ImageAccessDenied {
            field: "target.inline.image"
        })
    );
    assert_eq!(*ports.0.lock().unwrap(), [Call::Image]);

    let requested = machine_target();
    let materialized = materializer.materialize(&owner, &requested).await.unwrap();
    assert_eq!(materialized.inline, requested.inline);
    assert_eq!(
        materialized.agent_profile.id.as_str(),
        "agp_a2e647e8bf939eb443a8e69305d144a5"
    );
    assert_eq!(
        materialized.workspace_profile.id.as_str(),
        "wkp_ae4309f1267a871f1ddd1fae15fd8c16"
    );
    assert_eq!(
        materialized.sandbox_profile.id.as_str(),
        "sbp_0673fc2bce19bb4dac9d2f3dbd35def1"
    );
    let sandbox = store
        .sandbox_profile_revision(
            &materialized.sandbox_profile.id,
            materialized.sandbox_profile.revision,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (sandbox.content.cpu_millis, sandbox.content.memory_mib),
        (3_000, 4_096)
    );
    assert_eq!(sandbox.content.runtime_image, None);
    assert_eq!(*ports.0.lock().unwrap(), [Call::Image, Call::SelectedPool]);
    assert_eq!(
        materializer.materialize(&owner, &requested).await,
        Ok(materialized)
    );
    assert_eq!(
        *ports.0.lock().unwrap(),
        [Call::Image, Call::SelectedPool, Call::SelectedPool]
    );
}
