use super::super::AgentSandboxClient;
use cma_sandbox_adapter::runtime_stream::test_support::{arm_teardown_barrier, TeardownControl};

impl AgentSandboxClient {
    pub(crate) fn arm_next_stream_teardown_barrier(&self) -> TeardownControl {
        arm_teardown_barrier(&self.stream_teardown_barrier)
    }
}
