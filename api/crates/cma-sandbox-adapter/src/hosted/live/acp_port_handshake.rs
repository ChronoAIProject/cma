use super::acp::{ingress::identity, Bridge, CALL_DEADLINE, RETAINED_HISTORY_IDLE_DEADLINE};
use super::update_relay::UpdateRelay;
use super::{HostedAgentOpenSettings, HostedOpenReplyLoss};
use crate::ingress_budget::diagnostic::text;
use crate::AdapterError;
use cma_sandbox_contract::RetainedChoiceRestore;

#[path = "acp_handshake_auth.rs"]
mod authentication;
#[path = "acp_handshake_error_bridge.rs"]
mod errors;
#[path = "acp_port_retained_resume.rs"]
mod retained;
use crate::hosted::acp_handshake_rules::{
    attach_settings, loaded_for_settings, AttachSettings, Greeting, SessionAttachment,
};
use super::acp_open_completion::CurrentOpen;
use errors::{protected_setup_failure, unconfirmed_setup, validate_settings};

use crate::acp_handshake as native;

impl Bridge {
    // formal: blocked — Preserve the setup phase and original error category across protected startup. | Native permission descriptors, RPC failure and bounded diagnostic | Apply the protected mapping only when a provider, access or channel binding is present. Keep the original error otherwise. | hosted::live::acp_handshake::errors::error_tests::actual_handshake_settings_preserve_the_original_error
    pub(super) async fn handshake(
        &self,
        agent_id: &str,
        resume: Option<String>,
        cwd: String,
        settings: HostedAgentOpenSettings,
        updates: &UpdateRelay,
        open_reply_loss: Option<&dyn HostedOpenReplyLoss>,
    ) -> crate::Result<RetainedChoiceRestore> {
        let protected = settings.channel_tool.is_some()
            || settings.provider_tool.is_some()
            || settings.access_tool.is_some();
        let mut phase = "settings_validation";
        self.handshake_inner(
            agent_id,
            resume,
            cwd,
            settings,
            updates,
            open_reply_loss,
            &mut phase,
        )
        .await
        .map_err(|error| {
            if protected {
                protected_setup_failure(error, phase)
            } else {
                error
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    // formal: blocked — Establish the live writer through ACP and apply the selected settings sequence. | Tokio ACP calls | Apply hosted::acp_handshake_rules::attach_settings to pinned and recovery evidence and hosted::acp_handshake_rules::loaded_for_settings to the completed session branch and mode recovery. | hosted::live::acp::tests::open_completion_tests::retained_resume::restart_retries_the_same_confirmed_mode_after_exact_session_absence
    async fn handshake_inner(
        &self,
        agent_id: &str,
        resume: Option<String>,
        cwd: String,
        settings: HostedAgentOpenSettings,
        updates: &UpdateRelay,
        open_reply_loss: Option<&dyn HostedOpenReplyLoss>,
        phase: &mut &'static str,
    ) -> crate::Result<RetainedChoiceRestore> {
        validate_settings(&cwd, &settings)?;
        let _preparation_storage = self
            .ingress
            .as_ref()
            .map(|policy| {
                policy.reserve(
                    crate::ingress_budget::IngressClass::Data,
                    identity::handshake_plan(&cwd, &settings, self.agent_correlation_digest.len())?,
                )
            })
            .transpose()?;
        let mut timing =
            super::startup_timing::StartupTiming::for_agent(self.agent_correlation_digest.clone());
        *phase = "protocol_initialize";
        // An active prompt on the same pinned stream already has a configured
        // session. A full journal cannot append RPC replies until we return
        // the channel and its recorder acknowledges the outstanding prefix.
        let (recovering_prompt, pinned_prompt) = self.rejoining_prompt(resume.as_deref()).await;
        let greeting = if pinned_prompt {
            Greeting::Existing
        } else {
            self.greet(
                identity::initialization_params(),
                settings.already_initialized_error.as_ref(),
                resume.is_some(),
            )
            .await?
        };
        timing.completed("protocol_initialize");

        let tool_servers: Vec<_> = settings
            .channel_tool
            .as_ref()
            .map(|binding| binding.acp_server())
            .into_iter()
            .chain(
                settings
                    .provider_tool
                    .as_ref()
                    .map(|binding| binding.acp_server()),
            )
            .chain(
                settings
                    .access_tool
                    .as_ref()
                    .map(|binding| binding.acp_server()),
            )
            .collect();
        // An earlier attempt may have initialized this exact bridge and opened
        // the conversation before it was interrupted, leaving no identifier to
        // rejoin. Adopt only the single completed open the runtime proves for
        // this Agent's binding; its exact receipt is verified again below.
        let idle_resume =
            resume.is_some() && !recovering_prompt && settings.recovered_prompt.is_none();
        let resume = match (&greeting, resume, settings.open_completion) {
            (Greeting::Existing, None, Some(protocol)) => {
                *phase = "open_adoption";
                let digest = super::acp_open_completion::binding_digest_with_policy(
                    &cwd,
                    &tool_servers,
                    self.ingress.as_ref(),
                )?;
                match self.current_open_completion(protocol, &digest).await? {
                    CurrentOpen::Adopt(conversation) => {
                        tracing::info!("adopting the completed open of an interrupted attempt");
                        Some(conversation)
                    }
                    CurrentOpen::InFlight => {
                        return Err(AdapterError::Unavailable(text(
                            "an earlier open of this conversation is still completing",
                        )))
                    }
                    CurrentOpen::Legacy | CurrentOpen::Empty | CurrentOpen::Unproven => None,
                }
            }
            (_, resume, _) => resume,
        };
        *phase = "open_completion";
        let reopening = matches!(greeting, Greeting::Existing)
            && resume.as_deref().is_some_and(|conversation| {
                settings
                    .access_tool
                    .as_ref()
                    .is_some_and(|binding| binding.reopened_for(conversation))
            });
        let mut resume_reopen = false;
        let completion = if let (Greeting::Existing, Some(conversation), Some(protocol)) =
            (&greeting, resume.as_deref(), settings.open_completion)
        {
            let missing_confirmation = !reopening
                && (settings
                    .channel_tool
                    .as_ref()
                    .is_some_and(|binding| !binding.retained_for(conversation))
                    || settings
                        .provider_tool
                        .as_ref()
                        .is_some_and(|binding| !binding.retained_for(conversation))
                    || settings.access_tool.as_ref().is_some_and(|binding| {
                        !binding.retained_for(conversation) && !binding.rebinds(conversation)
                    }));
            if reopening && idle_resume && !settings.own_credential {
                let (proof, resume) = self
                    .reopened_session(protocol, conversation, &cwd, &tool_servers)
                    .await?;
                resume_reopen = resume;
                proof
            } else if missing_confirmation {
                let digest = super::acp_open_completion::binding_digest_with_policy(
                    &cwd,
                    &tool_servers,
                    self.ingress.as_ref(),
                )?;
                Some((
                    protocol,
                    self.read_open_completion(protocol, conversation, &digest)
                        .await?,
                ))
            } else {
                None
            }
        } else {
            None
        };
        let completed = completion.is_some();

        *phase = if matches!(greeting, Greeting::Existing) {
            "channel_tool_confirmation"
        } else {
            "channel_tool_capability"
        };
        if let Some(binding) = &settings.channel_tool {
            native::channel_tool(&greeting, resume.as_deref(), completed, reopening, |id| {
                binding.retained_for(id)
            })
            .map_err(|error| match error {
                native::SetupFailure::Unverified => unconfirmed_setup(),
                native::SetupFailure::Unsupported(message) => {
                    AdapterError::Unsupported(text(message))
                }
            })?;
        }
        *phase = if matches!(greeting, Greeting::Existing) {
            "provider_tool_confirmation"
        } else {
            "provider_tool_capability"
        };
        if let Some(binding) = &settings.provider_tool {
            native::provider_tool(
                &greeting,
                resume.as_deref(),
                completed,
                reopening,
                || binding.observed().is_some(),
                |id| binding.retained_for(id),
            )
            .map_err(|error| match error {
                native::SetupFailure::Unverified => unconfirmed_setup(),
                native::SetupFailure::Unsupported(message) => {
                    AdapterError::Unsupported(text(message))
                }
            })?;
        }
        *phase = if matches!(greeting, Greeting::Existing) {
            "access_tool_confirmation"
        } else {
            "access_tool_capability"
        };
        if let Some(binding) = &settings.access_tool {
            native::access_tool(
                &greeting,
                resume.as_deref(),
                completed,
                |id| binding.rebinds(id),
                |id| binding.retained_for(id),
            )
            .map_err(|error| match error {
                native::SetupFailure::Unverified => unconfirmed_setup(),
                native::SetupFailure::Unsupported(message) => {
                    AdapterError::Unsupported(text(message))
                }
            })?;
        }
        *phase = "authentication";
        if let (true, Some(subscription)) = (settings.own_credential, &self.subscription) {
            subscription.authenticate(self, pinned_prompt).await?;
        } else if settings.own_credential
            && resume.is_none()
            && matches!(greeting, Greeting::Fresh(_))
        {
            let Greeting::Fresh(hello) = &greeting else {
                unreachable!("fresh greeting was matched")
            };
            self.authenticate_owner(hello).await?;
        }

        timing.completed("protocol_access_setup");
        let setting_action = attach_settings(
            pinned_prompt,
            &greeting,
            settings.recovered_context_sequence,
        );
        let mut retry_mode = None;
        let (session, attachment) = match (greeting, resume) {
            (Greeting::Fresh(hello), Some(conversation)) => {
                *phase = "session_load";
                timing
                    .subphase(
                        "fresh_load",
                        "activate_session",
                        self.activate_session(conversation.clone(), updates),
                    )
                    .await?;
                timing
                    .subphase(
                        "fresh_load",
                        "session_load",
                        self.restore_session(
                            &conversation,
                            &cwd,
                            &tool_servers,
                            idle_resume && retained::supports_resume(&hello),
                        ),
                    )
                    .await
                    .map_err(|error| error.context("could not resume conversation"))?;
                (conversation, SessionAttachment::FreshLoad)
            }
            (Greeting::Fresh(_), None) => {
                *phase = "session_new";
                let started = timing
                    .subphase(
                        "fresh_new",
                        "session_new",
                        self.call(
                            "session/new",
                            serde_json::json!({ "cwd": cwd, "mcpServers": tool_servers }),
                        ),
                    )
                    .await?;
                let conversation =
                    super::acp_session_identity::read(&started, self.json_pools.is_some())?;
                if let (Some(claim), Some(protocol)) = (open_reply_loss, settings.open_completion) {
                    self.drop_proven_open_reply(
                        claim,
                        protocol,
                        &conversation,
                        &cwd,
                        &tool_servers,
                    )
                    .await?;
                }
                timing
                    .subphase(
                        "fresh_new",
                        "activate_session",
                        self.activate_session(conversation.clone(), updates),
                    )
                    .await?;
                (conversation, SessionAttachment::FreshNew)
            }
            (Greeting::Existing, Some(conversation)) => {
                *phase = "session_rejoin";
                let attachment = if !(reopening && completed)
                    && settings
                        .access_tool
                        .as_ref()
                        .is_some_and(|binding| binding.rebinds(&conversation))
                {
                    if settings.own_credential
                        || recovering_prompt
                        || settings.recovered_prompt.is_some()
                        || (!reopening
                            && (settings.channel_tool.is_some()
                                || settings.provider_tool.is_some()))
                    {
                        return Err(AdapterError::Rejected(text(
                            "prepared conversation has incompatible owner work",
                        )));
                    }
                    // The pinned provider keeps a live thread's old MCP config
                    // on load alone. Unsubscribe the idle prepared thread first,
                    // then load its same persisted identity with owner tools.
                    // A source-issued receipt is required before this branch;
                    // ordinary retained conversations never take it.
                    let mut rebinding = super::startup_timing::StartupTiming::new();
                    *phase = "prepared_session_close";
                    timing
                        .subphase(
                            "prepared_rejoin",
                            "session_close",
                            self.call(
                                "session/close",
                                serde_json::json!({ "sessionId": conversation }),
                            ),
                        )
                        .await?;
                    rebinding.completed("prepared_protocol_close");
                    *phase = "prepared_session_load";
                    timing
                        .subphase(
                            "prepared_rejoin",
                            "activate_session",
                            self.activate_session(conversation.clone(), updates),
                        )
                        .await?;
                    timing
                        .subphase(
                            "prepared_rejoin",
                            "session_load",
                            self.restore_session(&conversation, &cwd, &tool_servers, resume_reopen),
                        )
                        .await
                        .map_err(|error| error.context("could not bind prepared conversation"))?;
                    rebinding.completed("prepared_protocol_load");
                    SessionAttachment::PreparedRebind
                } else {
                    if idle_resume && !completed {
                        retry_mode = settings.open_completion;
                    }
                    timing
                        .subphase(
                            "existing_rejoin",
                            "activate_session",
                            self.activate_session(conversation.clone(), updates),
                        )
                        .await?;
                    SessionAttachment::LiveRejoin
                };
                tracing::info!("rejoining the conversation held by the runtime");
                (conversation, attachment)
            }
            (Greeting::Existing, None) => {
                return Err(AdapterError::Rejected(text(
                    "an initialized bridge requires the held conversation identifier",
                )));
            }
        };
        timing.completed("protocol_session");

        // A failed idle refresh can have closed its native session before load
        // completed. Applying settings here would reject forever before replay
        // can restore it. The restricted input accepts only the original refresh,
        // which loads this same ID and acknowledges all settings before publication.
        let retained = settings.retained_settings.as_ref();
        let restored = match setting_action {
            AttachSettings::DeferPermission => {
                // The recorder drains the active turn before the next prompt's permission check.
                self.defer_attach_permission(retained.map(|settings| settings.permission))
                    .await;
                RetainedChoiceRestore::NotAttempted
            }
            AttachSettings::ReplayContext => RetainedChoiceRestore::NotAttempted,
            AttachSettings::Restore => {
                let mode = retained
                    .map(|settings| super::acp_settings::permission_mode(settings.permission))
                    .or(settings.permission_mode.as_deref());
                let mode_reloaded = if let Some(mode) = mode {
                    *phase = "permission_mode";
                    self.restore_mode(
                        &session,
                        mode,
                        retry_mode
                            .map(|protocol| (protocol, cwd.as_str(), tool_servers.as_slice())),
                    )
                    .await
                    .map_err(|error| {
                        error.context_formatted(format_args!(
                            "conversation could not be held to permission mode {mode}"
                        ))
                    })?
                } else {
                    false
                };
                *phase = "retained_choices";
                self.restore_retained_configuration(
                    agent_id,
                    &session,
                    retained,
                    loaded_for_settings(attachment, mode_reloaded),
                    settings.channel_tool.is_some(),
                )
                .await?
            }
        };
        timing.completed("protocol_settings");
        if let Some((protocol, receipt)) = completion {
            *phase = "open_completion_recheck";
            self.recheck_open_completion(protocol, receipt).await?;
        }
        Ok(restored)
    }

    // formal: blocked — Confirm the provider response to the actual initialize call. | Timed RPC and retained response decoding | Use the history idle window only for a resumed session. Pass the original handshake reply and exact provider evidence to greeting. | hosted::live::acp::tests::initialize_tests::provider_must_explicitly_prove_its_existing_initialize_response
    async fn greet(
        &self,
        params: serde_json::Value,
        already_initialized_error: Option<&serde_json::Value>,
        resuming: bool,
    ) -> crate::Result<Greeting<super::retained_json::JsonFrame>> {
        let idle_deadline = if resuming {
            RETAINED_HISTORY_IDLE_DEADLINE
        } else {
            CALL_DEADLINE
        };
        let frame = self
            .call_frame_within("initialize", params, idle_deadline)
            .await?;
        let greeting = native::greeting(frame, already_initialized_error, |response| {
            super::acp::rpc_result("initialize", response)
        })?;
        if matches!(greeting, Greeting::Existing) {
            tracing::info!("runtime bridge was already initialized");
        }
        Ok(greeting)
    }
}
