use super::super::*;
use layer2_core::sandbox::binding::{
    map_profile, BindingAdmissionFence, BindingWork, ProvidedCredential, ProviderBinding,
};

pub(super) fn fixture_key() -> ProvidedCredential {
    ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap()
}

pub(in crate::sandbox::worker_tests::execution_tests::b2_mongo_contracts) async fn stage_binding(
    database: &mongodb::Database,
    custody: &impl SandboxCredentialCustody,
    sandbox: &mut Sandbox,
    at: &str,
) -> ProviderBinding {
    let key = fixture_key();
    let provider = layer2_core::profiles::AgentProvider::default();
    let profile = serde_json::json!({
        "schema_version": 1,
        "metadata": {"name": "b2-binding", "owner": {"kind": "human", "subject": sandbox.owner.as_str()}, "provider": "registered"},
        "model": {"access": "managed", "service": provider.connection_services().managed,
            "api_type": "supported", "model": "fixture-model", "thinking_effort": "medium"},
        "permission": {"action_mode": "guarded"}, "context": {},
        "environment": {"size": {"cpu_cores": 1, "memory_gib": 2},
            "workspace": {"type": "directory", "name": "binding-project"}}
    });
    let digest = format!(
        "sha256:{}",
        layer2_core::profiles::content_digest(&profile).unwrap()
    );
    let plan = map_profile(
        profile,
        &digest,
        provider,
        "supported",
        ProfileCapacityBounds {
            min_cpu_millis: 100,
            max_cpu_millis: 8_000,
            min_memory_mib: 128,
            max_memory_mib: 16_384,
        },
    )
    .unwrap();
    let mut binding = ProviderBinding::new(
        "b2-binding".into(),
        SubjectId::new("fixture-manager"),
        plan,
        key.sha256(),
        at.into(),
    )
    .unwrap();
    binding.work = BindingWork::ProvisionSandbox;
    binding.advance_revision(at.into()).unwrap();
    // Start from an already configured Binding. Sandbox admission still has
    // to fence this record and reserve its Workspace using the production writer.
    database
        .collection::<Document>("provider_bindings")
        .insert_one(doc! {
            "_id": &binding.binding_id, "document_schema_version": 1_i64,
            "revision": i64::try_from(binding.revision).unwrap(),
            "generation": i64::try_from(binding.generation).unwrap(), "pending": true,
            "record": mongodb::bson::serialize_to_document(&binding).unwrap(),
        })
        .await
        .unwrap();
    sandbox.id = binding.sandbox_id.clone();
    sandbox.owner = binding.owner.clone();
    sandbox.profile.content = binding
        .profile
        .environment
        .as_ref()
        .unwrap()
        .sandbox
        .clone();
    sandbox.profile.digest =
        layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
    sandbox.credential.source = binding.credential_source();
    sandbox.credential.reaches = sandbox.profile.content.service_scopes.clone();
    custody
        .insert(ManagedSandboxCredentials::binding_material(&binding, &key).unwrap())
        .await
        .unwrap();
    binding
}

pub(in crate::sandbox::worker_tests::execution_tests::b2_mongo_contracts) async fn admit_with_binding(
    store: &MongoSandboxStore,
    sandbox: Sandbox,
    at: &str,
    binding: Option<&ProviderBinding>,
) -> OperationContext {
    let Some(binding) = binding else {
        return admit(store, sandbox, at).await;
    };
    let id = sandbox.id.clone();
    let name = SandboxAdmissionName::Exact(sandbox.name.clone());
    let mut request = SandboxAdmission::new(sandbox, name, 1, at.into()).unwrap();
    request.binding = Some(BindingAdmissionFence::environment(binding));
    store.admit_sandbox(request).await.unwrap();
    store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap()
}
