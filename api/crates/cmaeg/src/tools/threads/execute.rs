//! Preflight reads, current authority check, and a single bounded platform write.
use super::*;

impl ToolsState {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn perform_thread_mutation(
        &self,
        caller: AgentCaller,
        channel: &ResolvedChannel,
        authority: &Authority,
        target: &Identity,
        operation: &Operation,
        client: &DiscordThreads,
        budget: &Budget,
    ) -> Result<Option<Thread>, ThreadOutcome> {
        tokio::time::timeout_at(
            budget.preflight_end(),
            self.thread_preflight(channel, authority, target, operation, client),
        )
        .await
        .map_err(|_| outcome(RestError::Unavailable))??;
        let operation_digest = sender_stop::digest(&serde_json::json!({
            "event": authority.event, "custody": authority.custody,
            "target": target, "operation": operation,
        }));
        let mut permit = client
            .sender_stop
            .as_ref()
            .map(|sender_stop| {
                sender_stop.begin_dispatch(
                    &channel.definition,
                    channel.version,
                    operation_digest.clone(),
                )
            })
            .transpose()
            .map_err(|_| revoked())?;
        let current = tokio::time::timeout_at(
            budget.preflight_end(),
            self.recheck_thread_authority(caller, authority),
        )
        .await
        .map_err(|_| outcome(RestError::Unavailable))?
        .map_err(|_| revoked())?;
        #[cfg(test)]
        {
            let gate = client
                .sender_stop
                .as_ref()
                .and_then(|sender_stop| sender_stop.recheck_gate.lock().unwrap().take());
            if let Some(gate) = gate {
                gate.pause().await;
            }
        }
        let credential = token(&current, &authority.bot).ok_or_else(revoked)?;
        budget.dispatch()?;
        if let Some(permit) = &mut permit {
            permit.start().map_err(|_| revoked())?;
        }
        let result = tokio::time::timeout_at(budget.write_end(), async {
            match operation {
                Operation::Manage { action, name } => {
                    client
                        .api
                        .manage_thread(credential, target, *action, name.as_deref())
                        .await
                }
                Operation::Create { request } => client
                    .api
                    .create_thread(credential, target, &authority.bot, request)
                    .await
                    .map(Some),
            }
        })
        .await
        .unwrap_or(Err(RestError::Unknown));
        if let Some(permit) = permit {
            permit.finish_dispatch(&result);
        }
        match (operation, result) {
            (Operation::Create { request }, Err(RestError::Unknown)) => {
                // Reconciliation has its own admission: Closing forbids even this follow-up.
                let mut permit = client
                    .sender_stop
                    .as_ref()
                    .map(|sender_stop| {
                        sender_stop.begin_dispatch(
                            &channel.definition,
                            channel.version,
                            sender_stop::digest(&(operation_digest, "reconcile")),
                        )
                    })
                    .transpose()
                    .map_err(|_| outcome(RestError::Unknown))?;
                let fresh = self
                    .recheck_thread_authority(caller, authority)
                    .await
                    .map_err(|_| outcome(RestError::Unknown))?;
                let credential =
                    token(&fresh, &authority.bot).ok_or_else(|| outcome(RestError::Unknown))?;
                if let Some(permit) = &mut permit {
                    permit.start().map_err(|_| outcome(RestError::Unknown))?;
                }
                let result = tokio::time::timeout_at(
                    budget.write_end(),
                    client.api.reconcile_created_thread(
                        credential,
                        target,
                        &authority.bot,
                        request,
                    ),
                )
                .await
                .unwrap_or(Err(RestError::Unknown));
                if let Some(permit) = permit {
                    permit.finish_dispatch(&result);
                }
                result.map(Some).map_err(|_| outcome(RestError::Unknown))
            }
            (_, result) => result.map_err(outcome),
        }
    }
    async fn thread_preflight(
        &self,
        channel: &ResolvedChannel,
        authority: &Authority,
        target: &Identity,
        operation: &Operation,
        client: &DiscordThreads,
    ) -> Result<(), ThreadOutcome> {
        let credential = token(channel, &authority.bot).ok_or_else(revoked)?;
        client
            .api
            .verify_bot(credential, &authority.bot)
            .await
            .map_err(outcome)?;
        client
            .api
            .check_thread_origin(credential, &authority.origin)
            .await
            .map_err(outcome)?;
        match operation {
            Operation::Create { .. } => {
                let message = client
                    .api
                    .message(credential, &authority.origin.id, &authority.message)
                    .await
                    .map_err(outcome)?;
                if !thread_authority::human_message(&message, &authority.activity.actor.id) {
                    return Err(revoked());
                }
                match client.api.thread_channel(credential, &target.id).await {
                    Ok(_) => {
                        return Err(ThreadOutcome::Rejected {
                            reason: "thread_already_exists".into(),
                        })
                    }
                    Err(RestError::NotFound) => {}
                    Err(error) => return Err(outcome(error)),
                }
            }
            Operation::Manage { action, .. } => {
                let value = client
                    .api
                    .thread_channel(credential, &target.id)
                    .await
                    .map_err(outcome)?;
                let thread = Thread::parse(&value, target).map_err(outcome)?;
                if thread.archived && *action == ThreadAction::Rename {
                    return Err(ThreadOutcome::Unsupported {
                        reason: "rename_requires_active_thread".into(),
                    });
                }
                if thread.archived && matches!(action, ThreadAction::Join | ThreadAction::Leave) {
                    return Err(ThreadOutcome::Unsupported {
                        reason: "membership_requires_active_thread".into(),
                    });
                }
            }
        }
        Ok(())
    }
}
