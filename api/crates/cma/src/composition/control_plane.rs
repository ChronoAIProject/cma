use super::*;
mod foundation;
mod workspace_recovery;

impl ControlPlaneComposition {
    pub(super) async fn assemble(
        config: &Config,
        stores: Arc<MongoStores>,
        worker_holder: String,
        #[cfg(feature = "qualification-hooks")] qualification: Option<cma_qualification::Registry>,
    ) -> Result<Self, String> {
        let credit_standing = super::credit_standing::compose(config, &stores).await?;
        if let Some(standing) = &credit_standing {
            stores
                .sandbox_model
                .install_credit_standing(standing.clone())?;
            stores
                .agent_lifecycle
                .install_credit_store(stores.sandbox_model.clone())?;
            stores
                .trigger_definitions
                .install_credit_store(stores.sandbox_model.clone())?;
        }
        let (runtime_switch_routes, runtime_switch_refresh) =
            crate::runtime_policy::Refresh::compose(
                stores.runtime_switch_database(),
                config.runtime_policy(),
                config.runtime_switch_writes,
            )
            .await?;
        let foundation::Foundation {
            creation_outcomes,
            deletions,
            standing,
            activity,
            documents,
            document_reclaimer,
            users,
            profile_policy,
            authoring_bounds,
            profile_scanner,
            settings,
            sandbox_policy,
            access_tools,
            provider_tool_routes,
            adapters,
            verification,
            adapter,
            auth,
            broker,
            browser_connections,
            connection_prerequisite,
            sandbox_service,
            live_agents,
            agent_manager,
            ownership,
            routing,
            shard_membership,
            workspace_admitted,
            workspace_service,
            resource_access,
            agent_page_origin,
            projections,
            observations,
            image_resolver,
            inline_lifecycle,
        } = foundation::compose(
            config,
            Arc::clone(&stores),
            &worker_holder,
            #[cfg(feature = "qualification-hooks")]
            qualification,
        )
        .await?;
        let runtime_canary_routes =
            routes::runtime_canaries(config, inline_lifecycle.clone())?.merge(
                routes::retained_runtime_transitions(config, &stores, adapter.clone())?,
            );
        let lifecycle_drain = inline_lifecycle.drain_handle();
        if let Some(manager) = &agent_manager {
            manager.register_lifecycle(lifecycle_drain.clone())?;
        }
        let projections = projections
            .with_lifecycle(inline_lifecycle.clone())
            .with_lifecycle_operations(inline_lifecycle.clone());
        let bindings = bindings::BindingComposition::new(
            &stores,
            layer2_core::sandbox::binding::BindingResources {
                sandboxes: sandbox_service.clone(),
                workspaces: workspace_service.clone(),
                agents: projections.agents(),
            },
            sandbox_policy.clone(),
            authoring_bounds,
        );
        let hierarchy = HierarchyReadService::new(stores.sandbox_model.clone())
            .with_detail_timings(config.features.sandbox_detail_timings)
            .with_resource_access(resource_access.clone());
        let runtime = runtime::RuntimeServices::new(config, &stores, adapter.clone())?;
        let operations: Arc<dyn OperationStore> = stores.operations.clone();
        let profiles = profiles::route_state(&stores, &operations, &settings, profile_policy);
        let hierarchy = HierarchyState::new(
            Arc::clone(&sandbox_service),
            Arc::clone(&workspace_service),
            hierarchy,
            Arc::clone(&operations),
        )
        .with_runtime_policy(config.runtime_policy())
        .with_runtime_updates(runtime.updates.clone())
        .with_retained_recovery(runtime.recovery.clone())
        .with_retained_reopening(runtime.reopen.clone())
        .with_user_directory(Arc::clone(&users))
        .with_sandbox_colors(layer2_core::sandbox::colors::SandboxColorService::new(
            stores.sandbox_colors.clone(),
            stores.sandbox_model.clone(),
            Arc::new(layer2_core::sandbox::colors::SystemColorRandom::new()),
        ));
        let (recorder, activity_worker) = activity::compose(config, &activity, &stores);
        let profile_authoring =
            profiles::authoring_router(config, &auth, authoring_bounds, &broker)?;
        let credential_authority =
            credentials::managed_credential_authority(config, auth.clone(), &stores);
        let credentials::SandboxCredentials {
            controller: sandbox_credentials,
            managed: managed_credentials,
        } = credentials::sandbox_credentials(
            config,
            &auth,
            &stores,
            broker.clone(),
            credential_authority.as_ref(),
        );
        let model_routes = routes::models(
            config,
            projections.reads(),
            sandbox_credentials.clone(),
            adapter.clone(),
        )?;
        let agent_skills = credentials::agent_skills(config, sandbox_credentials.clone())?;
        let limits = crate::control_admission::limiters(config, stores.request_limits.clone());
        let sandbox_receiver = adapter::sandbox_receiver(&stores, &routing, &adapter);
        let mut sandbox_lifecycle = SandboxLifecycleComposition::new(
            SandboxLifecycleDependencies {
                store: stores.sandbox_model.clone(),
                routing: routing.clone(),
                workspace_admitted,
                pending_homes: Arc::new(stores.admission_ceilings.pending_homes.clone()),
                title_budget: stores.request_limits.clone(),
                title_runtime: Arc::new(PlatformTitleEndpoint {
                    platform_base_url: config.runtime.platform_base_url.clone(),
                }),
                adapter: adapter.clone(),
                credentials: sandbox_credentials,
                managed_credentials,
                credential_store: stores.sandbox_credentials.clone(),
                sandbox_receiver: sandbox_receiver.clone(),
                workspace_receiver: sandbox_receiver,
                registry: Arc::clone(&live_agents),
                #[cfg(test)]
                workspaces: Arc::clone(&workspace_service),
                agents: projections.agents(),
                operations: projections.operations(),
                policy: sandbox_policy.clone(),
                skills: agent_skills,
                funding: runtime::funding(config, &stores, adapter.clone())?,
            },
            runtime::lifecycle_config(config, worker_holder.clone(), ownership.clone(), &stores),
        )?;
        sandbox_lifecycle.register_inline_lifecycle(lifecycle_drain);
        let relay = agent_manager::relay(
            config,
            &agent_manager,
            &sandbox_lifecycle,
            &stores,
            adapters.owner_controls,
            (
                auth.clone(),
                projections.reads(),
                resource_access.clone(),
                adapter.clone(),
            ),
        )?;
        let workers = crate::worker_supervision::Workers::new();
        let outbox = outbox::effects(config, &auth, &adapter, credential_authority.as_ref())?;
        // Erasure reads the same Event Gateway authority as channel unbind.
        let gateway = outbox.channels.as_ref().map(|(bots, _)| {
            bots.clone() as Arc<dyn crate::store::account_erasure::executor::GatewayResidue>
        });
        let account_erasure = account_erasure::compose(
            config,
            &stores,
            adapter.clone(),
            credential_authority.as_ref(),
            gateway,
            &worker_holder,
        )?;
        let outbox = outbox.worker(&stores, routing.clone(), &shard_membership, &workers);
        let wake = shard_membership.post_commit_wake(
            relay.as_ref(),
            routing.clone(),
            worker_holder.clone(),
        )?;
        sandbox_lifecycle
            .attach_reconciliation_wake(wake.reconciliation_wake(), wake.runtime_update_handoff());
        stores
            .sandbox_model
            .install_post_commit_wake(wake.clone())
            .map_err(|error| error.to_string())?;
        let admin = runtime_inventory::admin_state_for_mode(
            config.features,
            Arc::clone(&settings),
            access::sandbox_operators(&stores, &activity, config.features, wake.clone()),
            Arc::clone(&activity),
            Arc::clone(&adapter),
            config.runtime.warm_pool_v2_enabled(),
        )
        .with_user_directory(Arc::clone(&users))
        .with_maintenance(stores.sandbox_model.clone())
        .with_platform_spend(stores::platform_spend(&stores, &activity, &settings))
        .with_admission_ceilings(stores::admission_ceilings(&stores, config))
        .with_admission_control(stores::admission_control(&stores, config));
        let (admin, warm_pool_v2) = warm_pool_v2::attach(
            config,
            &stores,
            (adapters.agent_sandbox_pools, adapters.prepared),
            (&routing, &wake, &worker_holder),
            &sandbox_lifecycle,
            admin,
        )?;
        let admin = runtime.attach_admin(admin, &stores);
        let (admin, binding_diagnostics) = binding_diagnostics::compose(
            config,
            &agent_manager,
            &stores,
            &sandbox_lifecycle,
            admin,
        )?;
        let trigger = TriggerComposition::new(TriggerCompositionDependencies {
            standing: standing.clone(),
            common_first_messages: config.features.trigger_command_admission,
            agent_reads: projections.reads(),
            credentials: connection_prerequisite.clone(),
            stores: Arc::clone(&stores),
            directory: users,
            settings: Arc::clone(&settings),
            broker: broker.clone(),
            sandboxes: Arc::clone(&sandbox_service),
            workspaces: Arc::clone(&workspace_service),
            agents: projections.agents(),
            operations: Arc::clone(&operations),
            rate_limiters: Arc::clone(&limits),
            public_origin: config.public_url.clone(),
            worker_holder: worker_holder.clone(),
            profile_bounds: authoring_bounds,
            capacity: layer3_adapter::SandboxCapacity {
                cpu_millis: config.default_profiles.cpu_millis,
                memory_mib: config.default_profiles.memory_mib,
            },
            profile_scanner: profile_scanner.clone(),
            image_resolver: image_resolver.clone(),
        })?;
        let (trigger_routes, launch_scheduler) = trigger.into_parts();
        let context = AgentContextService::new(
            sandbox_service.clone(),
            workspace_service,
            projections.agents(),
            stores.sandbox_profiles.clone(),
            settings.clone(),
        );
        let media = media::compose(
            config,
            &stores,
            resource_access.clone(),
            auth.clone(),
            adapter.clone(),
        )?;
        let cancel_wake = media::cancel_wake(config, ownership.is_some());
        let account_presence = account_notices::presence(&auth);
        let guild_launches = guild_shares::launches(
            config,
            &stores,
            standing.clone(),
            account_presence.clone(),
            layer2_core::sandbox::agent_io::AgentCommandService::new(
                stores.sandbox_model.clone(),
                resource_access.clone(),
                auth.clone(),
            )
            .with_model_credit_required(config.features.model_credit_required)
            .with_model_funding(adapters.model_funding.clone()),
        );
        let guild_launch_ending = guild_shares::ending(config, &stores, guild_launches.clone());
        let (credit_refresh, usage_credit_receipts) = match credit_standing.as_ref() {
            Some(standing) => {
                let (worker, sender) = super::credit_standing::CreditRefreshWorker::new(
                    standing.clone(),
                    stores.sandbox_model.clone(),
                );
                let worker = worker.with_pause_worker(sandbox_lifecycle.credit_pause_worker());
                (Some(worker), Some((standing.issuer().to_owned(), sender)))
            }
            None => (None, None),
        };
        let low_checkpoint_owners = credit_standing.as_ref().map(|standing| {
            standing.clone()
                as Arc<dyn crate::store::sandbox_usage::checkpoint::LowCheckpointOwners>
        });
        let runtime_credit = credit_standing.as_ref().map(|standing| {
            standing.clone() as Arc<dyn layer2_core::sandbox::runtime_credit::RuntimeCreditGate>
        });
        let credit_hints = credit_standing
            .map(|standing| standing as Arc<dyn cma_auth::auth::account_notices::CreditHintSink>);
        let account_notices =
            account_notices::compose(config, &stores, guild_launches.clone(), credit_hints);
        let guild_work = super::guild_work::compose(config, &stores, &auth, &guild_launches)?;
        let command_scheduler = media::commands(
            crate::commands::ProductionCommandDependencies {
                source_guard: media::guard(&media),
                authority: guild_shares::command_authorizer(guild_launches, auth.clone()),
                access: resource_access.clone(),
                store: stores.sandbox_model.clone(),
                operations: projections.operations(),
                context: context.clone(),
            },
            worker_holder.clone(),
            ownership.clone(),
            config.features.command_reconcile_pacing,
            adapters.model_funding.clone(),
        )?
        .with_cancel_wake(cancel_wake.clone())
        .with_idle_discovery_pacing(stores.sandbox_model.agent_command_admitted.clone())
        .with_turn_terminal_wake(stores.sandbox_model.agent_turn_terminal.clone());
        let (sandbox_control_scheduler, sandbox_control_service) = access::sandbox_control(
            &stores,
            resource_access.clone(),
            auth.clone(),
            connection_prerequisite.clone(),
        );
        let deliverables = access::deliverables(
            stores.sandbox_model.clone(),
            &config.deployment_id,
            projections.reads(),
            resource_access.clone(),
            documents.clone(),
            adapter.clone(),
        );
        let agent_access = access::compose(
            &stores,
            auth.clone(),
            sandbox_policy,
            broker,
            resource_access.clone(),
            worker_holder.clone(),
            access::ToolServices {
                questions: guild_work.runs.as_ref().map(|worker| worker.questions()),
                ownership,
                cancel_wake,
                model_credit_required: config.features.model_credit_required,
                model_funding: adapters.model_funding,
                source: access_tools,
                documents: config.document_storage.as_ref().map(|_| documents.clone()),
                deliverables: deliverables.clone(),
                public_origin: config.public_url.clone(),
                task_experience: config.task_experience.clone(),
                github_connection_approval: config.features.github_connection_approval,
                requestable_service_catalog: config.features.requestable_service_catalog_v1,
                runtime_adapter: adapter.clone(),
                deployment_id: config.deployment_id.clone(),
                computer_recovery_enabled: config.features.computer_recovery_enabled,
                recovery_desktop_admitted: config.agent_manager_replicas.is_some(),
            },
        );
        let projections = projections.with_commands(agent_access.commands.clone());
        let responses_v2 = bindings::responses(
            &stores,
            agent_access.commands.clone(),
            projections.reads(),
            agent_page_origin,
            &bindings,
            config.gateway.as_ref(),
            config.features,
        )?;
        let event_workers = bots::event_worker_profiles(config, &stores, &settings);
        let metadata = routes::agent_metadata(&stores, resource_access.clone(), config);
        let guild_shares =
            guild_shares::router(config, &stores, standing.clone(), account_presence);
        let accounts = routes::accounts(
            config,
            &stores,
            deletions,
            standing,
            projections.reads(),
            sandbox_service,
        );
        let resource_routes = rest::profiles_router(profiles)
            .merge(runtime_canary_routes)
            .merge(accounts)
            .merge(guild_shares)
            .merge(rest::answer_deliverables_router(deliverables))
            .merge(media::router(media))
            .merge(rest::documents_router(documents.clone()))
            .merge(model_routes)
            .merge(agent_access.owner_routes)
            .merge(rest::event_workers::router(event_workers.clone()))
            .merge(routes::agent_files(
                stores.sandbox_model.clone(),
                resource_access.clone(),
                adapter.clone(),
                config,
                runtime_credit.clone(),
            ))
            .merge(rest::sandbox_commands_router(sandbox_control_service))
            .merge(metadata)
            .merge(capacity_recovery::router(
                &stores,
                resource_access.clone(),
                &mut sandbox_lifecycle,
                config.features.capacity_recovery_enabled,
            ))
            .merge(rest::resource_access_router(resource_access.clone()))
            .merge(profile_authoring)
            .merge(rest::hierarchy_router(hierarchy))
            .merge(projections.router(Arc::clone(&operations)))
            .merge(desktop::router(
                projections.reads(),
                adapter.clone(),
                config,
                stores.sandbox_model.clone(),
                runtime_credit,
            ))
            .merge(projections.conversation_router(
                context,
                sandbox_lifecycle.updates(),
                &config.public_url,
            ))
            .merge(responses_v2)
            .merge(projections.agent_events_router(config.features, sandbox_lifecycle.updates()))
            .merge(trigger_routes)
            .merge(layer1_public::rest::admin::router(admin))
            .merge(super::notifications::routes::router(
                config.features.notifications_enabled,
                &stores.runtime_switch_database(),
                stores.users.clone(),
                Some(stores.sandbox_model.clone()),
                &config
                    .auth_encryption_key
                    .notification_page_key(&config.deployment_id),
            ))
            .merge(runtime_switch_routes);
        let resource_routes =
            routes::resource_budgets(resource_routes, &bindings, config, &limits)?;
        let resource_routes = suggestion_control::routes(
            resource_routes,
            stores.sandbox_model.suggestion_control.clone(),
        );
        let (bot_routes, bots) = bots::BotComposition::build(bots::BotCompositionDependencies {
            config,
            stores: &stores,
            auth: auth.clone(),
            profiles: event_workers,
            image_resolver,
            connections: connection_prerequisite.clone(),
            profile_bounds: authoring_bounds,
            profile_scanner,
        })?;
        let bots::BotSetupComposition {
            router: resource_routes,
            actor_continuations,
        } = bots::compose_setup(
            config,
            stores.clone(),
            auth.clone(),
            settings.clone(),
            bots.as_ref(),
            agent_access.commands,
            resource_routes.merge(bot_routes),
        )?;
        let usage::Background {
            provenance_backfill,
            usage,
            usage_metrics,
        } = usage::background(config, &stores, adapters.runtime_capacity).await?;
        let usage = match low_checkpoint_owners {
            Some(owners) => usage.with_low_checkpoint_owners(owners),
            None => usage,
        };
        let usage = match usage_credit_receipts {
            Some((issuer, sender)) => usage.with_credit_receipts(issuer, sender),
            None => usage,
        };
        let usage_metrics = usage_metrics.with_measured_member(Some(&worker_holder));
        let resource_routes = resource_routes.merge(usage_metrics.router());
        let tool_routes = agent_access.tool_routes.merge(provider_tool_routes);
        let tool_routes = routes::tools(tool_routes, &auth, config)?;
        let routes = creation_outcomes::routes(resource_routes, creation_outcomes.as_deref());
        observations.finish(&relay, &sandbox_lifecycle, &projections)?;
        let router = routes::compose(
            routes,
            browser_connections,
            auth.clone(),
            recorder,
            (limits, config, &stores.settings),
            (
                // Keep health routes outside sign-in and inside the network limit.
                routes::health(&stores, &workers, config)
                    .await?
                    .merge(account_notices.router)
                    .merge(super::guild_events::router(config, &stores)),
                tool_routes,
            ),
            relay.as_ref(),
        );
        let router =
            personal_services::routes(router, config, &stores, &auth, &credential_authority);
        let router = binding_diagnostics::router(binding_diagnostics, router);
        let notification_order =
            crate::config::notifications_storage_required(&config.features).then(|| {
                cma_notifications::store::NotificationCommitOrder::new(
                    &stores.runtime_switch_database(),
                )
            });
        Ok(Self {
            provider_verification: verification,
            creation_outcomes,
            activity_worker,
            concurrency_settings: stores.settings.clone(),
            runtime_switch_refresh,
            workers,
            document_reclaimer,
            account_erasure,
            guild_launch_ending,
            account_notices: account_notices.worker,
            notification_order,
            credit_refresh,
            guild_work,
            worker_observations: runtime::worker_observations(config, &stores),
            router: agent_manager::internal_router(&relay, &agent_manager, router),
            agent_manager,
            agent_relay: relay,
            shard_router: shard_membership.router(),
            shard_membership: Some(shard_membership),
            creation_dispatcher: Some((inline_lifecycle, stores.auth.sign_in_wakes()?)),
            outbox: Some(outbox),
            auth,
            bindings,
            bots,
            actor_continuations,
            provenance_backfill,
            usage,
            usage_metrics,
            launch_scheduler,
            command_scheduler,
            sandbox_control_scheduler,
            sandbox_lifecycle,
            warm_pool_v2,
            runtime_pointer: runtime.pointer,
            agent_access_worker: agent_access.worker,
        })
    }
}
