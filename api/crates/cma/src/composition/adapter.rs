use crate::config::Config;
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner,
};
use layer3_adapter::{RuntimeHandle, SandboxAdapter};
use std::sync::{Arc, OnceLock};

use super::state::ProviderVerification;

pub(super) fn sandbox_receiver(
    stores: &crate::store::MongoStores,
    routing: &crate::agent_manager::shard_router::DispatchRouting,
    adapter: &Arc<dyn SandboxAdapter>,
) -> Arc<crate::agent_manager::takeover::DurableSandboxReceiverCustody> {
    use crate::agent_manager::takeover::{DurableSandboxReceiverCustody, MongoOperationGrant};

    Arc::new(DurableSandboxReceiverCustody::new(
        Arc::new(MongoOperationGrant {
            store: stores.sandbox_model.clone(),
            routing: routing.clone(),
        }),
        Arc::new(SandboxEpochTransport(adapter.clone())),
    ))
}

fn receiver_transport_error(error: layer3_adapter::AdapterError) -> SandboxStoreError {
    match error {
        layer3_adapter::AdapterError::RuntimeContractMismatch(_) => {
            SandboxStoreError::SandboxReceiverContractMismatch
        }
        error => SandboxStoreError::Unavailable(error.to_string()),
    }
}

struct SandboxEpochTransport(Arc<dyn SandboxAdapter>);

#[async_trait::async_trait]
impl crate::agent_manager::takeover::SandboxEpochReceiver for SandboxEpochTransport {
    async fn challenge(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        self.0
            .challenge_sandbox_owner(handle, owner)
            .await
            .map_err(receiver_transport_error)
    }

    async fn confirm(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        self.0
            .confirm_sandbox_owner(handle, confirmation)
            .await
            .map_err(receiver_transport_error)
    }
}

#[cfg(test)]
tokio::task_local! {
    pub(crate) static LEGACY_KUBE_FIXTURE: kube::Client;
}

pub(super) struct ProductionAdapters {
    pub verification: Vec<ProviderVerification>,
    pub model_funding: Option<Arc<layer2_core::sandbox::model_credit::AgentTurnFunding>>,
    pub runtime_capacity: Arc<layer3_adapter::agent_sandbox::RuntimeCapacityAuthority>,
    pub owned: Arc<dyn layer3_adapter::SandboxAdapter>,
    pub prepared: Arc<dyn layer3_adapter::SandboxAdapter>,
    pub owner_controls: layer3_adapter::owner_control::ControlRoutes,
    pub agent_sandbox_pools: Option<(
        Arc<layer3_adapter::agent_sandbox::AgentSandboxPools>,
        layer3_adapter::agent_sandbox::PoolReflectorHandle,
    )>,
}

pub(super) fn desktop_creation(
    config: &Config,
    adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
    stores: &crate::store::MongoStores,
) -> Result<Arc<layer2_core::sandbox::desktop_creation::DesktopCreationService>, String> {
    layer2_core::sandbox::desktop_creation::DesktopCreationService::with_runtime_hydrator(
        adapter.clone(),
        stores.released_runtime.clone(),
        config.desktop_verified_runtime_image.clone(),
        Some(crate::sandbox::runtime_attachment::RuntimeHydrator::shared(
            adapter,
            &config.deployment_id,
            stores.sandbox_model.clone(),
        )),
    )
    .map_err(str::to_owned)
}

pub(super) async fn production_adapter(
    config: &Config,
    store: Arc<crate::store::MongoSandboxStore>,
    subscriptions: Arc<crate::connections::CodexSubscriptions>,
    access_tools: Arc<dyn layer3_adapter::hosted::HostedAccessToolSource>,
    provider_tools: Arc<crate::store::MongoProviderToolSource>,
    standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
) -> Result<ProductionAdapters, String> {
    use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
    use layer3_adapter::hosted::{
        HostedDeployment, ProviderHostedBackend, ProviderHostedControlTransport,
    };
    use layer3_adapter::provider::SandboxClient;

    let mut owner_controls = Vec::new();
    let mut verification: Vec<ProviderVerification> = Vec::new();
    let subscriptions = crate::connections::RuntimeSubscriptions::new(store.clone(), subscriptions)
        .with_account_standing(standing);

    let mut routing_options = mongodb::options::ClientOptions::parse(&config.mongodb_uri)
        .await
        .map_err(|_| "runtime routing database unavailable")?;
    // Every transaction opens with a barrier read in this database (#3217).
    crate::store::transaction_barrier::bind(&mut routing_options, &config.mongodb_database);
    routing_options.cmap_event_handler = Some(mongodb::event::EventHandler::callback(
        crate::store::mongo_latency::observer(&routing_options, "routing"),
    ));
    let routing_client = mongodb::Client::with_options(routing_options)
        .map_err(|_| "runtime routing database unavailable")?;
    let runtime_database = routing_client.database(&config.mongodb_database);
    crate::store::isolation::verify_with_authority(&runtime_database, config.mongodb_authority)
        .await
        .map_err(|error| format!("runtime database authority is not usable: {error}"))?;
    let routing = crate::store::runtime_routing::MongoRuntimeRouting::open_prepared(
        &runtime_database,
        &config.deployment_id,
        config.runtime.allocate_agent_sandbox,
    )
    .await?;
    let mut backends = layer3_adapter::hosted::RuntimeBackends {
        routing,
        agent_sandbox: None,
        opensandbox: None,
        allocate_agent_sandbox: config.runtime.allocate_agent_sandbox,
        home_routes: None,
    };
    if !config.runtime.allocate_agent_sandbox || config.runtime.retain_opensandbox {
        let reclaimer = legacy_reclaimer(config)
            .await
            .map_err(|e| format!("legacy runtime cleanup authority is unavailable: {e}"))?
            .for_creator(config.deployment_id.clone());
        let client = SandboxClient::new(
            config.runtime.sandbox_base_url.clone(),
            config.runtime.sandbox_api_key.clone(),
        )
        .with_deferred_cleanup_authority(reclaimer);
        let proof = client.clone();
        verification.push(Box::pin(async move {
            proof
                .verify_cleanup_authority()
                .await
                .map_err(|e| format!("legacy runtime cleanup authority is unreadable: {e}"))
        }));
        let transport = ProviderHostedControlTransport::for_retained_opensandbox(client.clone())
            .map_err(|e| e.to_string())?
            .with_subscriptions(subscriptions.clone())
            .with_retained_json(config.features.retained_json)
            .with_coordinated_ingress(config.features.coordinated_ingress)
            .with_bounded_raw_output(config.features.bounded_raw_output)
            .with_bounded_permission_state(config.features.bounded_permission_state)
            .with_bounded_update_relay(config.features.bounded_update_relay)
            .with_output_json_budget(config.features.output_json_budget)
            .with_shared_runtime_output(config.features.shared_runtime_output);
        let transport = register_owner_control(config, "hosted", transport, &mut owner_controls);
        backends.opensandbox = Some(Arc::new(
            ProviderHostedBackend::new(client, transport, &config.deployment_id)
                .map_err(|e| e.to_string())?,
        ));
    }
    // Initialize the native gauges after retained transport construction.
    let runtime_capacity =
        layer3_adapter::agent_sandbox::RuntimeCapacityAuthority::new(config.runtime.capacity)?;
    let mut native_homes = None;
    let mut agent_sandbox_pools = None;
    let separate_native = config.runtime.agent_sandbox_connection.is_some()
        || config
            .runtime
            .agent_sandbox
            .as_ref()
            .is_some_and(|settings| settings.namespace != config.runtime.sandbox_namespace)
        || config
            .runtime
            .agent_sandbox_home_policy
            .as_ref()
            .is_some_and(|policy| policy.is_native_vct());
    if let Some(settings) = &config.runtime.agent_sandbox {
        let connection = layer3_adapter::agent_sandbox::resolve_kubernetes_connection(
            config.runtime.agent_sandbox_connection.as_ref(),
        )
        .await
        .map_err(|e| e.to_string())?;
        let verified = Arc::new(OnceLock::new());
        let serving_client = verified_kubernetes_client(&connection.client, verified.clone());
        let mut verify_home: Option<ProviderVerification> = None;
        if separate_native {
            if let Some(policy) = &config.runtime.agent_sandbox_home_policy {
                let homes: Arc<dyn layer3_adapter::HomeVolumeStore> = if policy.is_native_vct() {
                    let homes = layer3_adapter::agent_sandbox::NativeHomeVolumes::new(
                        serving_client.clone(),
                        settings.clone(),
                        &connection.authority,
                    )
                    .map_err(|e| e.to_string())?;
                    let proof = layer3_adapter::agent_sandbox::NativeHomeVolumes::new(
                        connection.client.clone(),
                        settings.clone(),
                        &connection.authority,
                    )
                    .map_err(|e| e.to_string())?;
                    let policy = policy.clone();
                    verify_home = Some(Box::pin(async move {
                        proof
                            .preflight(&policy)
                            .await
                            .map_err(|e| format!("native VCT authority is not usable: {e}"))
                    }));
                    Arc::new(homes)
                } else {
                    let homes = layer3_adapter::provider::PersistentHomeVolumes::namespaced(
                        serving_client.clone(),
                        &settings.namespace,
                        &config.deployment_id,
                        &connection.authority,
                    )
                    .map_err(|e| e.to_string())?;
                    let proof = layer3_adapter::provider::PersistentHomeVolumes::namespaced(
                        connection.client.clone(),
                        &settings.namespace,
                        &config.deployment_id,
                        &connection.authority,
                    )
                    .map_err(|e| e.to_string())?;
                    let policy = policy.clone();
                    verify_home = Some(Box::pin(async move {
                        proof
                            .preflight(&policy)
                            .await
                            .map_err(|e| format!("retained native seed is not usable: {e}"))
                    }));
                    Arc::new(homes)
                };
                native_homes = Some((homes, policy.clone()));
            }
        }
        // The Watch shares the serving client; gate its initial LIST until provider
        // verification sets `verified` so startup never hits refused watch restarts.
        let (reflector_ready_tx, reflector_ready_rx) = tokio::sync::watch::channel(false);
        let reflector = layer3_adapter::agent_sandbox::PoolReflectorCache::spawn_when_ready(
            serving_client.clone(),
            settings.clone(),
            reflector_ready_rx,
        );
        let preflight = layer3_adapter::agent_sandbox::AgentSandboxClient::new_with_authority(
            connection.client,
            settings.clone(),
            &connection.authority,
            runtime_capacity.clone(),
        )
        .map_err(|e| e.to_string())?;
        verification.push(Box::pin(async move {
            preflight
                .preflight()
                .await
                .map_err(|e| format!("agent-sandbox API unavailable: {e}"))?;
            if let Some(verify_home) = verify_home {
                verify_home.await?;
            }
            let _ = verified.set(());
            let _ = reflector_ready_tx.send(true);
            Ok(())
        }));
        let client = layer3_adapter::agent_sandbox::AgentSandboxClient::new_with_authority(
            serving_client,
            settings.clone(),
            &connection.authority,
            runtime_capacity.clone(),
        )
        .map_err(|e| e.to_string())?
        .with_staging_startup_failure(config.staging_startup_failure.clone())
        .with_warm_pool_v2_reflector(Arc::new(reflector.cache()));
        agent_sandbox_pools = Some((Arc::new(client.warm_pools().clone()), reflector));
        let transport = ProviderHostedControlTransport::for_agent_sandbox_with_transport(
            client.clone(),
            config.runtime.agent_sandbox_runtime_transport,
        )
        .map_err(|e| e.to_string())?
        .with_subscriptions(subscriptions)
        .with_retained_json(config.features.retained_json)
        .with_coordinated_ingress(config.features.coordinated_ingress)
        .with_bounded_raw_output(config.features.bounded_raw_output)
        .with_bounded_permission_state(config.features.bounded_permission_state)
        .with_bounded_update_relay(config.features.bounded_update_relay)
        .with_output_json_budget(config.features.output_json_budget)
        .with_shared_runtime_output(config.features.shared_runtime_output)
        .with_native_close_agent_lane(config.features.native_close_agent_lane);
        let transport = match &config.runtime.stale_turn_runtime_digest {
            Some(digest)
                if config.features.stale_turn_reconciliation
                    && config.features.stale_turn_terminal =>
            {
                transport
                    .with_qualified_stale_turn_image(digest.clone())
                    .map_err(|error| error.to_string())?
            }
            _ => transport,
        };
        let transport = match &config.runtime.staging_sandbox.open_reply_loss {
            Some(sandbox_id) => transport.with_open_reply_loss(
                sandbox_id.clone(),
                Arc::new(store.open_reply_loss_claim(sandbox_id.clone())),
            ),
            None => transport,
        };
        let transport = register_owner_control(config, "native", transport, &mut owner_controls);
        backends.agent_sandbox = Some(Arc::new(
            layer3_adapter::hosted::AgentSandboxBackend::new(client, transport)
                .with_single_exchange_file_reads(config.features.agent_file_single_exchange),
        ));
    }
    let mut home_store: Option<Arc<dyn layer3_adapter::HomeVolumeStore>> = None;
    let mut local_homes = None;
    if let Some(policy) = &config.runtime.home_policy {
        use layer3_adapter::provider::PersistentHomeVolumes;

        let connection = kube::Config::infer()
            .await
            .map_err(|_| "durable home Kubernetes authority is unavailable")?;
        let authority = connection.cluster_url.to_string();
        let client = layer3_adapter::kube_requests::client(connection)
            .map_err(|_| "durable home Kubernetes authority is unavailable")?;
        let verified = Arc::new(OnceLock::new());
        let build_homes = |client| {
            PersistentHomeVolumes::namespaced(
                client,
                &config.runtime.sandbox_namespace,
                &config.deployment_id,
                &authority,
            )
            .map_err(|e| format!("durable home authority is not usable: {e}"))
        };
        let homes = build_homes(verified_kubernetes_client(&client, verified.clone()))?;
        let proof = build_homes(client)?;
        let preflight = policy.clone();
        verification.push(Box::pin(async move {
            proof
                .preflight(&preflight)
                .await
                .map_err(|e| format!("durable home seed is not usable: {e}"))?;
            let _ = verified.set(());
            Ok(())
        }));
        let homes = Arc::new(homes) as Arc<dyn layer3_adapter::HomeVolumeStore>;
        home_store = Some(homes.clone());
        local_homes = Some((homes, policy.clone()));
    }
    if separate_native && (local_homes.is_some() || native_homes.is_some()) {
        let routes = Arc::new(
            layer3_adapter::RoutedHomeVolumes::new(local_homes, native_homes)
                .map_err(|e| e.to_string())?,
        );
        backends.home_routes = Some(routes.clone());
        home_store = Some(routes);
    }
    let deployment = HostedDeployment {
        image: layer3_adapter::released_image(config.runtime.sandbox_image.clone()),
        upstream_base_url: config.runtime.upstream_base_url.clone(),
        upstream_wire_api: config.runtime.upstream_wire_api.clone(),
        platform_base_url: config.runtime.platform_base_url.clone(),
        ..HostedDeployment::default()
    };
    deployment
        .contract()
        .map_err(|error| format!("hosted runtime image is not usable: {error}"))?;
    let backend: Arc<dyn layer3_adapter::hosted::HostedBackend> = Arc::new(backends);
    let spec = CodexSandboxSpec {
        deployment,
        ..CodexSandboxSpec::default()
    };
    // Preparation has storage and transport, with no owner tool providers.
    let mut prepared = CodexAdapter::new(backend.clone(), spec.clone());
    let mut adapter = CodexAdapter::new(backend, spec)
        .with_provider_tools(provider_tools)
        .with_access_tools(access_tools);
    if let Some(image) = &config.runtime.machine_sandbox_image {
        prepared = prepared
            .with_native_runtime_image(layer3_adapter::released_image(image.clone()))
            .map_err(|error| format!("prepared Machine runtime image is not usable: {error}"))?;
        adapter = adapter
            .with_native_runtime_image(layer3_adapter::released_image(image.clone()))
            .map_err(|error| format!("machine runtime image is not usable: {error}"))?;
    }
    if let Some(homes) = home_store {
        prepared = prepared.with_home_volumes(homes.clone());
        adapter = adapter.with_home_volumes(homes);
    }
    Ok(ProductionAdapters {
        verification,
        // None until the model gateway can attest to the paying credential and enforce phase limits.
        model_funding: None,
        runtime_capacity,
        owner_controls,
        agent_sandbox_pools,
        owned: Arc::new(adapter),
        prepared: Arc::new(prepared),
    })
}

fn verified_kubernetes_client(client: &kube::Client, verified: Arc<OnceLock<()>>) -> kube::Client {
    let raw = client.clone();
    let service = tower::service_fn(move |request| {
        let raw = raw.clone();
        let verified = verified.clone();
        async move {
            if verified.get().is_none() {
                return Err(kube::Error::Service(
                    "native runtime verification is pending".into(),
                ));
            }
            raw.send(request).await
        }
    });
    kube::Client::new(service, client.default_namespace()).with_valid_until(*client.valid_until())
}

#[cfg(test)]
#[tokio::test]
async fn native_transport_refuses_requests_until_provider_verification_completes() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let sent = Arc::new(AtomicUsize::new(0));
    let recorded = sent.clone();
    let provider = kube::Client::new(
        tower::service_fn(move |_request: axum::http::Request<kube::client::Body>| {
            recorded.fetch_add(1, Ordering::SeqCst);
            async { Ok::<_, kube::Error>(axum::http::Response::new(kube::client::Body::empty())) }
        }),
        "fixture",
    );
    let verified = Arc::new(OnceLock::new());
    let serving = verified_kubernetes_client(&provider, verified.clone());
    let request = || {
        axum::http::Request::post("/fixture")
            .body(kube::client::Body::empty())
            .unwrap()
    };
    assert!(serving.send(request()).await.is_err());
    assert_eq!(sent.load(Ordering::SeqCst), 0);

    verified.set(()).unwrap();
    assert!(serving.send(request()).await.unwrap().status().is_success());
    assert_eq!(sent.load(Ordering::SeqCst), 1);
}

fn register_owner_control(
    config: &Config,
    name: &str,
    transport: layer3_adapter::hosted::ProviderHostedControlTransport,
    routes: &mut layer3_adapter::owner_control::ControlRoutes,
) -> Arc<dyn layer3_adapter::hosted::HostedControlTransport> {
    if config.agent_manager_replicas.is_none() {
        return Arc::new(transport);
    }
    let route = layer3_adapter::owner_control::OwnerControlRoute::new(name);
    let transport: Arc<dyn layer3_adapter::hosted::HostedControlTransport> =
        Arc::new(transport.with_owner_router(route.clone()));
    routes.push((route, transport.clone()));
    transport
}

async fn legacy_reclaimer(
    config: &Config,
) -> Result<layer3_adapter::provider::BatchSandboxReclaimer, layer3_adapter::provider::ProviderError>
{
    use layer3_adapter::provider::BatchSandboxReclaimer;
    let namespace = config.runtime.sandbox_namespace.clone();
    #[cfg(test)]
    if let Ok(client) = LEGACY_KUBE_FIXTURE.try_with(Clone::clone) {
        return Ok(BatchSandboxReclaimer::namespaced(client, namespace));
    }
    BatchSandboxReclaimer::infer_namespaced(namespace).await
}
