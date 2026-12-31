//! The original plan for a retained offline checkpoint.

use cma_runtime_wire::home_request_equality::{same_snapshot_request, RetainedHomeRequest};
use cma_runtime_wire::home_snapshot::HomeSnapshotRequest;
use cma_runtime_wire::home_snapshot_export::HomeSnapshotConversationIdentity;
use serde::{Deserialize, Serialize};

use crate::runtime_binding::{same_runtime_binding, RuntimeBinding};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxBackgroundCheckpointPlan<Request> {
    pub snapshot: HomeSnapshotRequest<Request>,
    pub runtime: RuntimeBinding,
    pub conversations: Vec<HomeSnapshotConversationIdentity>,
    pub image: String,
}

/// Compare the full original allocation, runtime, image and ordered conversation identities.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures background_checkpoint_plan_equality_rule(left, right, equal)))]
pub fn same_background_checkpoint_plan<Request: RetainedHomeRequest>(
    left: &SandboxBackgroundCheckpointPlan<Request>,
    right: &SandboxBackgroundCheckpointPlan<Request>,
) -> bool {
    if !same_snapshot_request(&left.snapshot, &right.snapshot)
        || !same_runtime_binding(&left.runtime, &right.runtime)
        || left.conversations.len() != right.conversations.len()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.conversations.len(),
            left.conversations.len() == right.conversations.len(),
            home_request_equal(&left.snapshot, &right.snapshot),
            exact_runtime_binding_fields(&left.runtime) == exact_runtime_binding_fields(&right.runtime),
            forall|i: int| 0 <= i < index ==>
                #[trigger] checkpoint_conversation_fields(&left.conversations@[i])
                    == checkpoint_conversation_fields(&right.conversations@[i]),
        decreases left.conversations.len() - index,
    ))]
    while index < left.conversations.len() {
        let old = &left.conversations[index];
        let new = &right.conversations[index];
        if old.agent_id.as_str() != new.agent_id.as_str()
            || old.conversation_id.as_str() != new.conversation_id.as_str()
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(checkpoint_conversation_fields(&left.conversations@[index as int])
                    != checkpoint_conversation_fields(&right.conversations@[index as int]));
            }
            return false;
        }
        index += 1;
    }
    left.image.as_str() == right.image.as_str()
}
