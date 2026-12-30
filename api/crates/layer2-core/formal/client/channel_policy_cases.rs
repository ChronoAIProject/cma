use layer2_core::sandbox::channel_usage::{same_channel_policy_fence, ChannelPolicyFence};
use vstd::prelude::*;

verus! {

pub fn check_channel_policy_fence(sandbox: &str, at: &str, revision: u64) {
    let result = same_channel_policy_fence(
        ChannelPolicyFence { sandbox, created_at: at, revision: Some(revision) },
        ChannelPolicyFence { sandbox: "one", created_at: "first", revision: Some(7) },
    );
    let initial = same_channel_policy_fence(
        ChannelPolicyFence { sandbox: "one", created_at: "first", revision: None },
        ChannelPolicyFence { sandbox: "one", created_at: "first", revision: Some(0) },
    );
    let wrong_sandbox = same_channel_policy_fence(
        ChannelPolicyFence { sandbox: "two", created_at: "first", revision: Some(7) },
        ChannelPolicyFence { sandbox: "one", created_at: "first", revision: Some(7) },
    );
    let wrong_incarnation = same_channel_policy_fence(
        ChannelPolicyFence { sandbox: "one", created_at: "second", revision: Some(7) },
        ChannelPolicyFence { sandbox: "one", created_at: "first", revision: Some(7) },
    );
    let stale = same_channel_policy_fence(
        ChannelPolicyFence { sandbox: "one", created_at: "first", revision: Some(6) },
        ChannelPolicyFence { sandbox: "one", created_at: "first", revision: Some(7) },
    );
    assert(result == (sandbox@ == "one"@ && at@ == "first"@ && revision == 7)
        && initial && !wrong_sandbox && !wrong_incarnation && !stale); // checks channel_policy_fence_rule with check_channel_policy_fence in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_policy_revocation_blocks_stale_append_and_stale_replay
}

}
