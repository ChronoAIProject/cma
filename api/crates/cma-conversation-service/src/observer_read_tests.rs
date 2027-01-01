mod observation_tests;
mod response_observation;
mod window_probe_tests;

use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use async_trait::async_trait;
use layer2_core::{
    resource_access::*,
    sandbox::{
        agent_operation_test_support::{read_service as service, StubResources},
        command_test_support::NOW,
        observer_read_test_support::{
            context, create, history, replace_history, revoke, setup, source, Authority, Reply,
            Source,
        },
        store::{
            AgentLogStore, AgentStore, InMemorySandboxStore, PageRequest, SandboxStore,
            SandboxStoreError, WorkspaceStore, WorktreeStore,
        },
        *,
    },
    AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
