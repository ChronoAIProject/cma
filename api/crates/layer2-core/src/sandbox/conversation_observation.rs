pub use cma_sandbox_domain::agent_runtime_metadata::{
    AgentDescriptionSource, AgentRuntimeMetadata,
};

pub(super) fn record_task_preview(
    metadata: &mut AgentRuntimeMetadata,
    text: &str,
) -> Option<super::AgentLogKind> {
    if metadata
        .description
        .as_ref()
        .is_some_and(|value| !value.trim().is_empty())
        && (metadata.description_source == Some(AgentDescriptionSource::ProviderTitle)
            || (metadata.description_source == Some(AgentDescriptionSource::PromptPreview)
                && !metadata.description_is_setup_preview))
    {
        return None;
    }
    metadata.description = Some(
        super::AgentTitle::fallback(Some(text.trim()))
            .as_str()
            .to_owned(),
    );
    metadata.description_source = Some(AgentDescriptionSource::PromptPreview);
    metadata.description_is_setup_preview = false;
    Some(super::AgentLogKind::RuntimeMetadataChanged {
        metadata: metadata.clone(),
    })
}

pub use cma_sandbox_domain::agent_read_records::AgentTurnUsage;

pub use cma_sandbox_domain::agent_observation_records::{AgentObservations, AgentUsageCheckpoint};
