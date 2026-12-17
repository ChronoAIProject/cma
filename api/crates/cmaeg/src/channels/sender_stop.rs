use super::state::{ManagementError, ManagementState};
use cmaeg_core::channel::{ChannelDefinition, Source};

pub(super) fn revokes_threads(current: &ChannelDefinition, desired: &ChannelDefinition) -> bool {
    current.sources.iter().any(|source| {
        let Source::Discord {
            bot_id,
            thread_lifecycle: was_enabled,
            ..
        } = source
        else {
            return false;
        };
        current.secrets.discord_bot_token != desired.secrets.discord_bot_token
            || !desired.sources.iter().any(|next| {
                matches!(next, Source::Discord { bot_id: next_bot, thread_lifecycle, .. }
                    if next_bot == bot_id && (!*was_enabled || *thread_lifecycle))
            })
    })
}

pub(super) fn operation(fingerprint: &str) -> cma_resource_execution_protocol::Digest {
    cma_resource_execution_protocol::Digest::new(&crate::discord::mutation::hash(&(
        "cmaeg.discord-thread-revocation.v1",
        fingerprint,
    )))
    .unwrap()
}

pub(super) fn pending(error: impl std::fmt::Display) -> ManagementError {
    tracing::warn!(reason = %error, scope = "local_process", "Discord thread sender stop remains pending");
    ManagementError::Record(crate::records::RecordError::Unavailable(
        "discord_thread_sender_stop_pending; retry the original channel mutation".into(),
    ))
}

pub(super) async fn delete(
    state: &ManagementState,
    definition: &ChannelDefinition,
    version: u64,
) -> Result<(), ManagementError> {
    if definition
        .sources
        .iter()
        .any(|source| matches!(source, Source::Discord { .. }))
    {
        state
            .sender_stop
            .close_for_delete(definition, version, operation(&format!("delete:{version}")))
            .await
            .map_err(pending)?;
    }
    Ok(())
}
