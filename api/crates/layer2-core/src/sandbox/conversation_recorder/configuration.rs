use super::*;

impl DurableAgentUpdateRecorder {
    pub fn with_cached_input(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure cached input before sharing the recorder")
            .cached_input = enabled;
        self
    }

    pub(super) fn usage_write_policy<'a>(
        &self,
        update: &'a layer3_adapter::ConversationUpdate,
    ) -> std::borrow::Cow<'a, layer3_adapter::ConversationUpdate> {
        use layer3_adapter::ConversationUpdate;
        use std::borrow::Cow;
        let ConversationUpdate::Usage(usage) = update else {
            return Cow::Borrowed(update);
        };
        if self.cached_input
            || (usage.cached_input_tokens.is_none() && usage.last_cached_input_tokens.is_none())
        {
            return Cow::Borrowed(update);
        }
        let mut usage = usage.clone();
        usage.cached_input_tokens = None;
        usage.last_cached_input_tokens = None;
        Cow::Owned(ConversationUpdate::Usage(usage))
    }

    #[cfg(feature = "test-support")]
    pub fn publish_live_fixture(&self, fragment: AgentLiveFragment) {
        self.live.publish(Some(fragment));
    }

    #[cfg(feature = "test-support")]
    pub fn live_subscriber_count(&self, id: &AgentId) -> usize {
        self.live.subscriber_count(id)
    }

    pub fn install_live_source(&self, source: Arc<dyn AgentLiveSource>) {
        assert!(
            self.live_source.set(source).is_ok(),
            "live source installed twice"
        );
    }

    pub fn subscribe_local(&self, id: &AgentId) -> AgentLiveSubscription {
        self.live.subscribe(id)
    }

    pub fn subscribe_local_head(&self, id: &AgentId) -> AgentHeadSubscription {
        self.live.subscribe_head(id)
    }

    /// A peer hint wakes the existing durable reader; it carries no transcript
    /// content and cannot replace that reader's current authorization checks.
    pub fn notify_owned_head(
        &self,
        id: &AgentId,
        authority: &crate::agent_ownership::Authority,
    ) -> bool {
        if authority.token.agent_id != *id || !authority.is_current() {
            return false;
        }
        self.live.publish_head(id);
        true
    }
}
