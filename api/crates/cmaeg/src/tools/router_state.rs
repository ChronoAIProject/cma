use super::{SenderStopCoordinator, ToolsState};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct ToolsRouterState {
    pub tools: ToolsState,
    pub sender_stop: Arc<SenderStopCoordinator>,
}

impl ToolsRouterState {
    pub fn with_sender_stop(tools: ToolsState, sender_stop: Arc<SenderStopCoordinator>) -> Self {
        Self { tools, sender_stop }
    }

    pub fn into_tools(mut self) -> ToolsState {
        self.tools.discord_threads = self
            .tools
            .discord_threads
            .map(|client| Arc::from(client.with_sender_stop(self.sender_stop)));
        self.tools
    }
}
