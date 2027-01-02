use crate::byte_sink::{field_u64, ByteSink};
use sha2::{Digest, Sha256};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_ledger_retirement_spec.rs");

pub const LEDGER_RETIREMENT_SNAPSHOT_FORMAT: &str = "runtime-ledger-retirement-observation-v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LEDGER_RETIREMENT_RESOURCES: usize = 16_384;
pub const MAX_LEDGER_RETIREMENT_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;

mod retirement_encoding {
    use super::*;
    // Rule — Prefix the Agent ID with the exact agent discriminator and retirement domain.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_retired_agent_rule(old(sink).written(), final(sink).written(), agent@)))]
    pub fn encode_retired_agent(agent: &str, sink: &mut impl ByteSink) {
        sink.append(b"chrono.runtime.ledger.retirement.v1\0");
        field_u64(sink, "agent");
        field_u64(sink, agent);
    }

    // Rule — Prefix the exact workspace and worktree names with the worktree discriminator and retirement domain.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures encode_retired_worktree_rule(old(sink).written(), final(sink).written(), workspace@, name@)))]
    pub fn encode_retired_worktree(workspace: &str, name: &str, sink: &mut impl ByteSink) {
        sink.append(b"chrono.runtime.ledger.retirement.v1\0");
        field_u64(sink, "worktree");
        field_u64(sink, workspace);
        field_u64(sink, name);
    }
}

pub(crate) use retirement_encoding::{encode_retired_agent, encode_retired_worktree};

// formal: core — Hash the verified Agent key frame using sha2. | runtime_ledger_retirement::retirement_encoding::encode_retired_agent
pub fn ledger_retired_agent_key(agent: &str) -> String {
    let mut hash = Sha256::new();
    encode_retired_agent(agent, &mut hash);
    crate::byte_sink::digest_hex(&hash.finalize().into())
}

// formal: core — Hash the verified Worktree key frame using sha2. | runtime_ledger_retirement::retirement_encoding::encode_retired_worktree
pub fn ledger_retired_worktree_key(workspace: &str, name: &str) -> String {
    let mut hash = Sha256::new();
    encode_retired_worktree(workspace, name, &mut hash);
    crate::byte_sink::digest_hex(&hash.finalize().into())
}

use serde::{Deserialize, Serialize};

use crate::{runtime_ledger_maintenance::valid_sha256, RuntimeStatusRequest};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeLedgerRetirementSnapshot {
    pub format: String,
    pub sandbox_id: String,
    pub home_identity: String,
    pub generation: u64,
    pub sandbox_revision: u64,
    pub observed_at: String,
    pub source_sha256: String,
    pub agents_observed: u64,
    pub worktrees_observed: u64,
    /// Only complete, settled deletion observations enter these sorted sets.
    /// Missing records and terminal resources with outstanding work stay out.
    pub deleted_agents: Vec<String>,
    pub removed_worktrees: Vec<String>,
}

impl RuntimeLedgerRetirementSnapshot {
    /// Verify a historical snapshot against independently recorded bytes and
    /// runtime lineage. Provider finality requires its own live evidence.
    pub fn decode_for(
        bytes: &[u8],
        expected_sha256: &str,
        request: &RuntimeStatusRequest,
    ) -> Option<Self> {
        if bytes.len() > MAX_LEDGER_RETIREMENT_SNAPSHOT_BYTES
            || request.validate().is_err()
            || expected_sha256 != format!("{:x}", Sha256::digest(bytes))
        {
            return None;
        }
        let snapshot: Self = serde_json::from_slice(bytes).ok()?;
        (snapshot.validate()
            && snapshot.sandbox_id == request.sandbox_id
            && snapshot.home_identity == request.home_identity
            && snapshot.generation == request.generation)
            .then_some(snapshot)
    }

    pub fn validate(&self) -> bool {
        self.format == LEDGER_RETIREMENT_SNAPSHOT_FORMAT
            && !self.sandbox_id.is_empty()
            && self.sandbox_id.len() <= 256
            && !self.sandbox_id.chars().any(char::is_control)
            && crate::valid_home_identity(&self.home_identity)
            && self.generation > 0
            && self.sandbox_revision > 0
            && !self.observed_at.is_empty()
            && self.observed_at.len() <= 64
            && !self.observed_at.chars().any(char::is_control)
            && time::OffsetDateTime::parse(
                &self.observed_at,
                &time::format_description::well_known::Rfc3339,
            )
            .is_ok()
            && valid_sha256(&self.source_sha256)
            && self.agents_observed <= MAX_LEDGER_RETIREMENT_RESOURCES as u64
            && self.worktrees_observed <= MAX_LEDGER_RETIREMENT_RESOURCES as u64
            && self.deleted_agents.len() as u64 <= self.agents_observed
            && self.removed_worktrees.len() as u64 <= self.worktrees_observed
            && ordered(&self.deleted_agents)
            && ordered(&self.removed_worktrees)
    }

    pub fn contains_agent(&self, agent: &str) -> bool {
        self.deleted_agents
            .binary_search(&ledger_retired_agent_key(agent))
            .is_ok()
    }

    pub fn contains_worktree(&self, workspace: &str, name: &str) -> bool {
        self.removed_worktrees
            .binary_search(&ledger_retired_worktree_key(workspace, name))
            .is_ok()
    }
}

// Rule — Every retirement digest is canonical and the complete bounded list is strictly ascending.
#[doc(hidden)]
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == retirement_digest_order(values@)))]
pub fn ordered(values: &[String]) -> bool {
    if values.len() > MAX_LEDGER_RETIREMENT_RESOURCES {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= values.len(), values.len() <= MAX_LEDGER_RETIREMENT_RESOURCES,
            forall |i: int| 0 <= i < index ==> retirement_digest_valid(#[trigger] values@[i]),
            forall |i: int| 0 < i < index ==> retirement_digest_less(values@[i - 1], #[trigger] values@[i]),
        decreases values.len() - index,
    ))]
    while index < values.len() {
        let current = values[index].as_str();
        if !valid_sha256(current) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!retirement_digest_valid(values@[index as int]));
            }
            return false;
        }
        if index != 0 {
            let previous = values[index - 1].as_str();
            if !crate::runtime_ledger_collection::byte_order(
                previous.as_bytes(),
                current.as_bytes(),
            ) {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(!retirement_digest_less(values@[index as int - 1], values@[index as int]));
                }
                return false;
            }
        }
        index += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retirement_keys_are_namespaced_and_component_boundaries_are_unambiguous() {
        assert_ne!(
            ledger_retired_agent_key("a/b"),
            ledger_retired_worktree_key("a", "b")
        );
        assert_ne!(
            ledger_retired_worktree_key("a/b", "c"),
            ledger_retired_worktree_key("a", "b/c")
        );
        assert!(valid_sha256(&ledger_retired_agent_key("fixture-agent")));
    }

    #[test]
    fn duplicate_unsorted_and_malformed_retirement_sets_are_refused() {
        let first = "a".repeat(64);
        let second = "b".repeat(64);
        assert!(ordered(&[first.clone(), second.clone()]));
        assert!(!ordered(&[first.clone(), first.clone()]));
        assert!(!ordered(&[second, first]));
        assert!(!ordered(&["A".repeat(64)]));
        assert!(!ordered(&["a".repeat(63)]));
    }

    #[test]
    fn snapshot_validation_rejects_invalid_scope_time_counts_and_format() {
        let snapshot = RuntimeLedgerRetirementSnapshot {
            format: LEDGER_RETIREMENT_SNAPSHOT_FORMAT.into(),
            sandbox_id: "fixture".into(),
            home_identity: "a".repeat(43),
            generation: 1,
            sandbox_revision: 1,
            observed_at: "2026-11-11T00:00:00Z".into(),
            source_sha256: "b".repeat(64),
            agents_observed: 1,
            worktrees_observed: 0,
            deleted_agents: vec![ledger_retired_agent_key("agent")],
            removed_worktrees: vec![],
        };
        assert!(snapshot.validate());
        let identity = RuntimeStatusRequest {
            sandbox_id: snapshot.sandbox_id.clone(),
            home_identity: snapshot.home_identity.clone(),
            generation: snapshot.generation,
        };
        let bytes = serde_json::to_vec_pretty(&snapshot).unwrap();
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        let decoded =
            RuntimeLedgerRetirementSnapshot::decode_for(&bytes, &sha256, &identity).unwrap();
        assert!(decoded.contains_agent("agent"));
        assert_eq!(decoded.source_sha256, snapshot.source_sha256);
        let mut different_lineage = identity.clone();
        different_lineage.home_identity = "z".repeat(43);
        assert!(
            RuntimeLedgerRetirementSnapshot::decode_for(&bytes, &sha256, &different_lineage)
                .is_none()
        );
        let mut reformatted = serde_json::to_vec(&snapshot).unwrap();
        assert!(
            RuntimeLedgerRetirementSnapshot::decode_for(&reformatted, &sha256, &identity).is_none()
        );
        reformatted.resize(MAX_LEDGER_RETIREMENT_SNAPSHOT_BYTES + 1, b' ');
        let oversized_sha256 = format!("{:x}", Sha256::digest(&reformatted));
        assert!(RuntimeLedgerRetirementSnapshot::decode_for(
            &reformatted,
            &oversized_sha256,
            &identity
        )
        .is_none());
        for case in 0..7 {
            let mut invalid = snapshot.clone();
            match case {
                0 => invalid.generation = 0,
                1 => invalid.sandbox_revision = 0,
                2 => invalid.agents_observed = 0,
                3 => invalid.agents_observed = MAX_LEDGER_RETIREMENT_RESOURCES as u64 + 1,
                4 => invalid.observed_at = "invalid timestamp".into(),
                5 => invalid.home_identity = "invalid home".into(),
                _ => invalid.format = "future observation".into(),
            }
            assert!(!invalid.validate(), "case {case}");
            let bytes = serde_json::to_vec(&invalid).unwrap();
            let sha256 = format!("{:x}", Sha256::digest(&bytes));
            assert!(
                RuntimeLedgerRetirementSnapshot::decode_for(&bytes, &sha256, &identity).is_none(),
                "case {case}"
            );
        }
    }
}
