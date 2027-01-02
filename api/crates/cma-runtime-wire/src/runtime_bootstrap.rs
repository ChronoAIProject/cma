use std::time::Duration;

use crate::agent_sandbox::model::dns_label;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::std_specs::hash::{hash_set_inv, lemma_hash_set_insert_ensures_if_obeys_deep_eq};
#[cfg(verus_keep_ghost)]
include!("runtime_bootstrap_spec.rs");

pub const RUNTIME_BOOTSTRAP_LABEL: &str = "dev.chrono.cma.runtime-bootstrap";
pub const RUNTIME_HOME_LAYOUT_LABEL: &str = "dev.chrono.cma.home-layout";
pub const NATIVE_ASSIGNMENT_DEADLINE: Duration = Duration::from_secs(30);
pub const MAX_RUNTIME_BOOTSTRAP_BYTES: usize = 64 * 1024;
pub const RUNTIME_BOOTSTRAP_SOCKET: &str = "/var/lib/cma-runtime/assignment.sock";

// Rule — Accept a Pod UID exactly when its bytes satisfy the DNS label grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == pod_uid_rule(value.spec_bytes())))]
pub fn valid_pod_uid(value: &str) -> bool {
    dns_label(value)
}

use crate::wire::v4::{
    AgentReopenOutcome, BootstrapRuntimeRequest, BootstrapRuntimeResponse,
    RestoreAndReopenBatchRequest, RestoreAndReopenBatchResponse,
};
use crate::{runtime::DEFAULT_HOME_DIRECTORY, AdapterError, Result, WorkspaceSource};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

mod staging_startup;
pub use crate::runtime_versions::RUNTIME_BOOTSTRAP_VERSION;
pub use staging_startup::StagingStartupFailure;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeBootstrapRequest {
    pub version: u16,
    pub pod_uid: String,
    pub environment: BTreeMap<String, String>,
    /// Operator-owned qualification, outside the tenant environment map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staging_startup_failure: Option<StagingStartupFailure>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub staging_startup_confirmed: bool,
}

impl std::fmt::Debug for RuntimeBootstrapRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeBootstrapRequest")
            .field("version", &self.version)
            .field("pod_uid", &self.pod_uid)
            .field("environment", &"<redacted>")
            .field(
                "staging_startup_failure",
                &self.staging_startup_failure.is_some(),
            )
            .finish()
    }
}

impl RuntimeBootstrapRequest {
    pub fn validate(&self) -> Result<()> {
        let value = |name: &str| self.environment.get(name).map(String::as_str).unwrap_or("");
        let generation = value("CHRONO_RUNTIME_GENERATION");
        if self.version != RUNTIME_BOOTSTRAP_VERSION
            || !valid_pod_uid(&self.pod_uid)
            || self
                .staging_startup_failure
                .as_ref()
                .is_some_and(|fault| !fault.valid_for_assignment(value("CHRONO_SANDBOX_ID")))
            || self.staging_startup_confirmed && self.staging_startup_failure.is_none()
            || self.environment.len() > 128
            || self.environment.iter().any(|(name, value)| {
                name.is_empty()
                    || name.len() > 128
                    || name.as_bytes()[0].is_ascii_digit()
                    || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || value.len() > 16 * 1024
                    || value.contains('\0')
            })
            || value("CHRONO_SANDBOX_ID").is_empty()
            || value("CHRONO_SANDBOX_ID").len() > 256
            || value("CHRONO_SANDBOX_ID").chars().any(char::is_whitespace)
            || generation
                .parse::<u64>()
                .ok()
                .is_none_or(|g| g == 0 || g.to_string() != generation)
            || !crate::valid_home_identity(value("CHRONO_RUNTIME_HOME_IDENTITY"))
            || !crate::provider_finality::digest(value("CHRONO_RUNTIME_CONTROL_TOKEN"))
            || self.environment.contains_key("CHRONO_RUNTIME_POD_UID")
            || self
                .environment
                .contains_key("CHRONO_RUNTIME_BOOTSTRAP_SOCKET")
        {
            return Err(invalid());
        }
        if serde_json::to_vec(self).map_err(|_| invalid())?.len() > MAX_RUNTIME_BOOTSTRAP_BYTES {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn request_sha256(&self) -> Result<String> {
        self.validate()?;
        crate::provider_request_digest(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeBootstrapReceipt {
    pub version: u16,
    pub pod_uid: String,
    pub request_sha256: String,
}

impl RuntimeBootstrapReceipt {
    pub fn for_request(request: &RuntimeBootstrapRequest) -> Result<Self> {
        Ok(Self {
            version: RUNTIME_BOOTSTRAP_VERSION,
            pod_uid: request.pod_uid.clone(),
            request_sha256: request.request_sha256()?,
        })
    }

    pub fn validate_for(&self, request: &RuntimeBootstrapRequest) -> Result<()> {
        if self != &Self::for_request(request)? {
            return Err(invalid());
        }
        Ok(())
    }
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("runtime pool assignment is invalid".into())
}

/// Admit readiness for the exact lifecycle request, after reply authentication.
/// Use this entry point for runtimes admitted with the default home directory.
pub fn validate_bootstrap_receipt(
    request: &BootstrapRuntimeRequest,
    response: &BootstrapRuntimeResponse,
) -> Result<()> {
    validate_bootstrap_receipt_for_home(request, response, Path::new(DEFAULT_HOME_DIRECTORY))
}

/// Admit readiness using the home directory from trusted runtime configuration.
pub fn validate_bootstrap_receipt_for_home(
    request: &BootstrapRuntimeRequest,
    response: &BootstrapRuntimeResponse,
    runtime_home: &Path,
) -> Result<()> {
    let plan = &request.request;
    let receipt = &response.receipt;
    let workspace = &receipt.default_workspace;
    let name = &plan.default_workspace.name;
    let source_commit = workspace.source_commit.as_deref();
    let source_matches = match &plan.default_workspace.source {
        WorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
            source_commit == Some(commit.as_str()) && commit_id(commit)
        }
        WorkspaceSource::RepositorySnapshot { .. } => source_commit.is_some_and(commit_id),
        WorkspaceSource::Init | WorkspaceSource::Clone { .. } => source_commit.is_none(),
    };
    if response.authority_fence != request.authority_fence
        || receipt.rt_op_id != plan.rt_op_id
        || workspace.workspace_id != plan.default_workspace.workspace_id
        || workspace.name != plan.default_workspace.name
        || !runtime_home.is_absolute()
        || name.is_empty()
        || name.len() > 64
        || name.starts_with('.')
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        || Path::new(&workspace.path).as_os_str() != runtime_home.join(name).as_os_str()
        || !commit_id(&workspace.resolved_commit)
        || !source_matches
        || receipt.install_commands.len() != plan.install.commands.len()
        || receipt
            .install_commands
            .iter()
            .enumerate()
            .any(|(index, command)| {
                usize::try_from(command.index) != Ok(index)
                    || command.exit_code != 0
                    || !crate::provider_finality::digest(&command.stdout_sha256)
                    || !crate::provider_finality::digest(&command.stderr_sha256)
            })
    {
        return Err(AdapterError::Rejected(
            "runtime bootstrap receipt does not match the admitted operation".into(),
        ));
    }
    Ok(())
}

fn commit_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A Reopened outcome carries the conversation. A fault carries only its slot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReopenOutcome<'a> {
    Reopened(&'a str, &'a str),
    AgentFault(&'a str),
}

/// Rule — Require the exact fence and operation, then one ordered reply
/// per distinct requested slot. A successful reply must keep its conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures reopen_batch_receipt_result(request, reply, slots, outcomes, accepted)))]
pub fn reopen_batch_receipt(
    request: (u64, &str),
    reply: (u64, &str),
    slots: &[(&str, &str)],
    outcomes: &[ReopenOutcome<'_>],
) -> bool {
    if request.0 != reply.0 || request.1 != reply.1 || slots.len() != outcomes.len() {
        return false;
    }
    let mut seen = HashSet::<String>::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            request.0 == reply.0, request.1@ == reply.1@,
            index <= slots.len(), slots.len() == outcomes.len(),
            hash_set_inv(&seen),
            forall |key: Seq<char>| #[trigger] seen.deep_view().contains(key)
                <==> exists |i: int| 0 <= i < index && (#[trigger] slots@[i]).0@ == key,
            forall |i: int| 0 <= i < index
                ==> reopen_outcome_matches(#[trigger] slots@[i], outcomes@[i]),
            forall |i: int, j: int| #![trigger slots@[i], slots@[j]]
                0 <= i < j < index ==> slots@[i].0@ != slots@[j].0@,
        decreases slots.len() - index,
    ))]
    while index < slots.len() {
        let slot = slots[index];
        let key = slot.0.to_owned();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost previous = seen;
            let ghost previous_keys = seen.deep_view();
            let ghost prior_key = key;
        }
        let inserted = seen.insert(key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(vstd::laws_eq::obeys_deep_eq::<String>()) by {
                reveal(vstd::laws_eq::obeys_deep_eq);
            }
            lemma_hash_set_insert_ensures_if_obeys_deep_eq(&previous, &seen, prior_key, inserted);
        }
        if !inserted {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(previous_keys.contains(slot.0@));
                let earlier = choose |i: int| 0 <= i < index
                    && (#[trigger] slots@[i]).0@ == slot.0@;
                assert(slots@[earlier].0@ == slots@[index as int].0@);
            }
            return false;
        }
        let matches = match outcomes[index] {
            ReopenOutcome::Reopened(agent, conversation) => {
                agent == slot.0 && conversation == slot.1
            }
            ReopenOutcome::AgentFault(agent) => agent == slot.0,
        };
        if !matches {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!reopen_outcome_matches(slots@[index as int], outcomes@[index as int]));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(reopen_outcome_matches(slots@[index as int], outcomes@[index as int]));
            assert forall |key: Seq<char>| #[trigger] seen.deep_view().contains(key)
                == (exists |i: int| 0 <= i <= index && (#[trigger] slots@[i]).0@ == key) by {
                if key == slot.0@ {
                    assert(slots@[index as int].0@ == key);
                } else if seen.deep_view().contains(key) {
                    assert(previous_keys.contains(key));
                } else if exists |i: int| 0 <= i <= index && (#[trigger] slots@[i]).0@ == key {
                    let i = choose |i: int| 0 <= i <= index && (#[trigger] slots@[i]).0@ == key;
                    assert(i < index);
                    assert(previous_keys.contains(key));
                }
            }
            assert forall |i: int, j: int| #![trigger slots@[i], slots@[j]]
                0 <= i < j <= index implies slots@[i].0@ != slots@[j].0@ by {
                if j == index {
                    assert(previous_keys.contains(slots@[i].0@));
                    assert(!previous_keys.contains(slot.0@));
                }
            }
        }
        index += 1;
    }
    true
}

/// Admit exactly one ordered receipt for each retained slot and conversation.
// formal: core — Project the original wire fence, operation, ordered slots and outcome variants. | runtime_bootstrap::reopen_batch_receipt
pub fn validate_reopen_batch_receipt(
    request: &RestoreAndReopenBatchRequest,
    response: &RestoreAndReopenBatchResponse,
) -> Result<()> {
    let slots = request
        .request
        .agents
        .iter()
        .map(|agent| (agent.agent_id.as_str(), agent.conversation_id.0.as_ref()))
        .collect::<Vec<_>>();
    let outcomes = response
        .receipt
        .agents
        .iter()
        .map(|outcome| match outcome {
            AgentReopenOutcome::Reopened(reopened) => ReopenOutcome::Reopened(
                reopened.agent_id.as_str(),
                reopened.conversation_id.0.as_ref(),
            ),
            AgentReopenOutcome::AgentFault(fault) => {
                ReopenOutcome::AgentFault(fault.agent_id.as_str())
            }
        })
        .collect::<Vec<_>>();
    if !reopen_batch_receipt(
        (request.authority_fence, &request.request.rt_op_id),
        (response.authority_fence, &response.receipt.rt_op_id),
        &slots,
        &outcomes,
    ) {
        return Err(AdapterError::Rejected(
            "runtime reopen receipt does not match the admitted batch".into(),
        ));
    }
    Ok(())
}
