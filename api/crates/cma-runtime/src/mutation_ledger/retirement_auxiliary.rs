//! Preserve reservation and process projections alongside the journal sources.
use super::{authority, field, invalid, Kind, ResourceKey, Result, RuntimeConfig, Sha256};
use cma_runtime::ledger_format_checks::ledger_root;
use cma_runtime::retirement_intake::{
    auxiliary_generation, inventory_flag, inventory_key_width, scope_inventory,
};
use cma_runtime::retirement_walk::{
    cleanup_owner, cleanup_width, process_width, scope_width, CleanupKey,
};
use sha2::Digest;

pub(super) const CLEANUP: &str = "SELECT scope,resource,available,NULL,NULL,NULL,
    length(scope)+length(CAST(resource AS BLOB))+1 FROM cleanup_budget
    WHERE (scope,resource)>(?,?) ORDER BY scope,resource LIMIT 65";
pub(super) const SCOPES: &str = "SELECT scope,'',pending,processes,NULL,NULL,length(scope)+16
    FROM scope_budget WHERE scope>? ORDER BY scope LIMIT 65";
pub(super) const PROCESSES: &str = "SELECT scope,agent,cwd,home,NULL,NULL,
    length(scope)+length(CAST(agent AS BLOB))+length(CAST(cwd AS BLOB))+length(CAST(home AS BLOB))
    FROM logical_processes WHERE (scope,agent)>(?,?) ORDER BY scope,agent LIMIT 65";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Auxiliary {
    Cleanup {
        scope: Vec<u8>,
        resource: String,
        available: bool,
    },
    Scope {
        scope: Vec<u8>,
        pending: i64,
        processes: i64,
    },
    Process {
        scope: Vec<u8>,
        agent: String,
        cwd: String,
        home: String,
    },
}

impl Auxiliary {
    // formal: core — Project columns by source kind and require an exact SQLite availability tag. | retirement_intake::inventory_flag
    pub(super) fn read(row: &rusqlite::Row<'_>, kind: Kind) -> Result<Self> {
        let scope = row.get(0).map_err(|_| invalid())?;
        Ok(match kind {
            Kind::Cleanup => Self::Cleanup {
                scope,
                resource: row.get(1).map_err(|_| invalid())?,
                available: inventory_flag(row.get(2).map_err(|_| invalid())?).ok_or_else(invalid)?,
            },
            Kind::Scopes => Self::Scope {
                scope,
                pending: row.get(2).map_err(|_| invalid())?,
                processes: row.get(3).map_err(|_| invalid())?,
            },
            Kind::Processes => Self::Process {
                scope,
                agent: row.get(1).map_err(|_| invalid())?,
                cwd: row.get(2).map_err(|_| invalid())?,
                home: row.get(3).map_err(|_| invalid())?,
            },
            _ => return Err(invalid()),
        })
    }

    // formal: no decision — Borrow the auxiliary key and supply the empty key for scope counters.
    pub(super) fn key(&self) -> (&[u8], &str) {
        match self {
            Self::Cleanup {
                scope, resource, ..
            } => (scope, resource),
            Self::Scope { scope, .. } => (scope, ""),
            Self::Process { scope, agent, .. } => (scope, agent),
        }
    }

    // formal: core — Charge all logical auxiliary columns without losing either process path. | retirement_walk::process_width
    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::Cleanup { scope, resource, .. } => cleanup_width(scope.len(), resource.len()),
            Self::Scope { scope, .. } => scope_width(scope.len()),
            Self::Process { scope, agent, cwd, home } => {
                process_width(scope.len(), agent.len(), cwd.len(), home.len())
            }
        }
    }

    pub(super) fn hash_into(&self, digest: &mut Sha256) {
        let (scope, key) = self.key();
        digest.update([match self {
            Self::Cleanup { .. } => 5,
            Self::Scope { .. } => 6,
            Self::Process { .. } => 7,
        }]);
        field(digest, Some(scope));
        field(digest, Some(key.as_bytes()));
        match self {
            Self::Cleanup { available, .. } => digest.update([u8::from(*available)]),
            Self::Scope {
                pending, processes, ..
            } => {
                digest.update(pending.to_be_bytes());
                digest.update(processes.to_be_bytes());
            }
            Self::Process { cwd, home, .. } => {
                field(digest, Some(cwd.as_bytes()));
                field(digest, Some(home.as_bytes()));
            }
        }
    }

    // formal: core — Reject a separate Skill cleanup reservation after canonical decoding and generation checks. | retirement_walk::cleanup_owner
    pub(super) fn validate(&self, config: &RuntimeConfig, generation: u64) -> Result<()> {
        let component = |name: &str| {
            crate::paths::safe_component(name, "ledger component").map_err(|_| invalid())
        };
        let process_scope = |is_process| {
            if !auxiliary_generation(generation, is_process, config.home_identity.as_deref()) {
                Err(invalid())
            } else {
                Ok(())
            }
        };
        match self {
            Self::Cleanup { resource, .. } => {
                if !inventory_key_width(resource.len()) {
                    return Err(invalid());
                }
                let key: ResourceKey = serde_json::from_str(resource).map_err(|_| invalid())?;
                if !cma_runtime::enforcement::exact_bytes(
                    authority::key(&key)?.as_bytes(),
                    resource.as_bytes(),
                ) {
                    return Err(invalid());
                }
                let kind = key.cleanup_kind();
                process_scope(matches!(kind, CleanupKey::Process))?;
                if !cleanup_owner(kind) {
                    return Err(invalid());
                }
                match key {
                    ResourceKey::Worktree { workspace, name } => {
                        component(&workspace)?;
                        component(&name)?;
                    }
                    ResourceKey::AgentHome { agent_id }
                    | ResourceKey::AgentProcess { agent_id, .. } => component(&agent_id)?,
                    ResourceKey::AgentSkill { .. } => {}
                }
            }
            Self::Scope {
                pending, processes, ..
            } => {
                if !scope_inventory(
                    *pending,
                    *processes,
                    generation,
                    config.home_identity.as_deref(),
                ) {
                    return Err(invalid());
                }
            }
            Self::Process {
                agent, cwd, home, ..
            } => {
                component(agent)?;
                process_scope(true)?;
                if !inventory_key_width(cwd.len())
                    || !inventory_key_width(home.len())
                    || !ledger_root(
                        &crate::paths::path_parts(std::path::Path::new(home)),
                        &crate::paths::path_parts(&config.agent_home(agent)),
                    )
                    || crate::worktree::parse_path(&config.home, std::path::Path::new(cwd))
                        .is_none()
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}

impl ResourceKey {
    // formal: no decision — Project the resource discriminant without interpreting the stored key.
    pub(super) fn cleanup_kind(&self) -> CleanupKey {
        match self {
            ResourceKey::Worktree { .. } => CleanupKey::Worktree,
            ResourceKey::AgentHome { .. } => CleanupKey::Home,
            ResourceKey::AgentProcess { .. } => CleanupKey::Process,
            ResourceKey::AgentSkill { .. } => CleanupKey::Skill,
        }
    }
}
