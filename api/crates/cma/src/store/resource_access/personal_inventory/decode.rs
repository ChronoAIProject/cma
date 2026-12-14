//! Complete source decoders are reused once per resource per snapshot.
use super::*;
use crate::store::{
    agent_reads::read_list_agent, resource_access::records, sandboxes::read_sandbox,
    workspaces::read_workspace, worktrees::read_worktree,
};
use layer2_core::resource_access::{ResourceLineage, ResourceSelector, ResourceTarget};
use mongodb::bson::{RawBsonRef, RawDocument};
use std::collections::BTreeMap;

// Borrow the row so nested Agents can use the same decoder as selection.
// Near Mongo's size limit the value follows in a separate, untagged document.
pub(super) fn frame(
    row: &RawDocument,
) -> Result<(&str, Option<&RawDocument>), ResourceAccessStoreError> {
    let mut kind = None;
    let mut value = None;
    for item in row {
        let (key, field) = item.map_err(|_| ResourceAccessStoreError::Corrupt)?;
        match (key.as_str(), field) {
            ("personal_inventory_source", RawBsonRef::String(tag)) if kind.is_none() => {
                kind = Some(tag)
            }
            ("value", RawBsonRef::Document(data)) if value.is_none() => value = Some(data),
            _ => return Err(ResourceAccessStoreError::Corrupt),
        }
    }
    Ok((kind.ok_or(ResourceAccessStoreError::Corrupt)?, value))
}
#[derive(Default)]
pub(super) struct Sources {
    agents: BTreeMap<String, Agent>,
    trees: BTreeMap<String, Document>,
    workspaces: BTreeMap<String, Document>,
    sandboxes: BTreeMap<String, Document>,
    policies: BTreeMap<String, Document>,
    shares: BTreeMap<String, Document>,
}
impl Sources {
    pub fn captured(agents: &[Agent]) -> Self {
        Self {
            agents: agents
                .iter()
                .map(|agent| (agent.id.to_string(), agent.clone()))
                .collect(),
            ..Self::default()
        }
    }

    pub fn insert(
        &mut self,
        kind: &str,
        raw: &RawDocument,
        max_rows: usize,
        consume: &mut impl FnMut(&str, Document) -> Result<(), ResourceAccessStoreError>,
    ) -> Result<(), ResourceAccessStoreError> {
        if kind == "agent" {
            let agent =
                read_list_agent(raw.as_bytes()).map_err(|_| ResourceAccessStoreError::Corrupt)?;
            if self.agents.insert(agent.id.to_string(), agent).is_some()
                || self.agents.len() > max_rows
            {
                return Err(ResourceAccessStoreError::Corrupt);
            }
            return Ok(());
        }
        let document: Document = tracing::debug_span!(target: "cma.agent_inventory", "bson_decode")
            .in_scope(|| mongodb::bson::deserialize_from_slice(raw.as_bytes()))
            .map_err(|_| ResourceAccessStoreError::Corrupt)?;
        let (map, limit) = match kind {
            "worktree" => (&mut self.trees, max_rows),
            "workspace" => (&mut self.workspaces, max_rows),
            "sandbox" => (&mut self.sandboxes, max_rows),
            "policy" => (&mut self.policies, max_rows),
            "share" => (
                &mut self.shares,
                max_rows * (MAX_ACTIVE_RESOURCE_SHARES + 1),
            ),
            _ => return consume(kind, document),
        };
        let id = document
            .get_str("_id")
            .map_err(|_| ResourceAccessStoreError::Corrupt)?
            .to_owned();
        if map.insert(id, document).is_some() || map.len() > limit {
            return Err(ResourceAccessStoreError::Corrupt);
        }
        Ok(())
    }
    #[tracing::instrument(
        level = "debug",
        target = "cma.agent_inventory",
        name = "record_decode",
        skip_all
    )]
    pub fn page(
        self,
        mut orphaned: Option<&mut Vec<layer2_core::sandbox::store::AgentProvenanceOmission>>,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        let Sources {
            agents,
            trees: source_trees,
            workspaces: source_workspaces,
            sandboxes: source_sandboxes,
            policies: source_policies,
            shares,
        } = self;
        let mut sandbox_shares: BTreeMap<String, Vec<_>> = BTreeMap::new();
        let mut agent_shares: BTreeMap<(String, String), Vec<_>> = BTreeMap::new();
        for document in shares.values() {
            let parent = document
                .get_str("sandbox_id")
                .map_err(|_| ResourceAccessStoreError::Corrupt)?;
            let share = records::read_share(&layer2_core::SandboxId(parent.into()), document)?;
            match &share.selector {
                ResourceSelector::Sandbox { sandbox_id } if sandbox_id.as_str() == parent => {
                    sandbox_shares.entry(parent.into()).or_default().push(share);
                }
                ResourceSelector::Agent { agent_id } => {
                    agent_shares
                        .entry((parent.into(), agent_id.to_string()))
                        .or_default()
                        .push(share);
                }
                _ => return Err(ResourceAccessStoreError::Corrupt),
            }
        }
        let mut rows = Vec::new();
        let mut trees = BTreeMap::new();
        let mut workspaces = BTreeMap::new();
        let mut sandboxes = BTreeMap::new();
        let mut policies = BTreeMap::new();
        for (_, agent) in agents {
            let tree = cached(&mut trees, &source_trees, agent.worktree_id.as_str(), |d| {
                read_worktree(d).map_err(|_| ResourceAccessStoreError::Corrupt)
            })?;
            let workspace = cached(
                &mut workspaces,
                &source_workspaces,
                agent.workspace_id.as_str(),
                |d| read_workspace(d).map_err(|_| ResourceAccessStoreError::Corrupt),
            )?;
            let key = agent.sandbox_id.as_str();
            if let Some(orphaned) = orphaned.as_deref_mut() {
                if !source_sandboxes.contains_key(key) {
                    if source_policies.contains_key(key)
                        || sandbox_shares.contains_key(key)
                        || agent_shares.contains_key(&(key.to_owned(), agent.id.to_string()))
                    {
                        return Err(ResourceAccessStoreError::Corrupt);
                    }
                    ResourceLineage::validate_agent_parent_records(&agent, &workspace, &tree)?;
                    orphaned.push(layer2_core::sandbox::store::AgentProvenanceOmission {
                        agent,
                        workspace,
                        worktree: tree,
                    });
                    continue;
                }
            }
            let sandbox = cached(
                &mut sandboxes,
                &source_sandboxes,
                agent.sandbox_id.as_str(),
                |d| read_sandbox(d).map_err(|_| ResourceAccessStoreError::Corrupt),
            )?;
            let policy = source_policies
                .get(agent.sandbox_id.as_str())
                .map(|_| {
                    cached(
                        &mut policies,
                        &source_policies,
                        agent.sandbox_id.as_str(),
                        records::read_policy,
                    )
                })
                .transpose()?;
            let mut shares = sandbox_shares
                .get(agent.sandbox_id.as_str())
                .cloned()
                .unwrap_or_default();
            shares.extend(
                agent_shares
                    .get(&(agent.sandbox_id.to_string(), agent.id.to_string()))
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            shares.sort_by(|a, b| a.id.cmp(&b.id));
            let target = ResourceTarget::Agent {
                agent_id: agent.id.clone(),
            };
            let snapshot = ResourceAccessSnapshot {
                lineage: ResourceLineage {
                    agent: Some(agent),
                    worktree: Some(tree),
                    workspace: Some(workspace),
                    sandbox,
                },
                policy,
                shares,
            };
            snapshot.scope(&target)?;
            rows.push(snapshot);
        }
        Ok(rows)
    }
}
fn cached<T: Clone>(
    cache: &mut BTreeMap<String, T>,
    source: &BTreeMap<String, Document>,
    id: &str,
    decode: impl FnOnce(&Document) -> Result<T, ResourceAccessStoreError>,
) -> Result<T, ResourceAccessStoreError> {
    if let Some(record) = cache.get(id) {
        return Ok(record.clone());
    }
    let record = decode(source.get(id).ok_or(ResourceAccessStoreError::Corrupt)?)?;
    cache.insert(id.to_owned(), record.clone());
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_frames_allow_only_a_tag_and_an_optional_document() {
        let tag = doc! {"personal_inventory_source":"agent"}.to_vec().unwrap();
        let (kind, value) = frame(RawDocument::from_bytes(&tag).unwrap()).unwrap();
        assert_eq!(kind, "agent");
        assert!(value.is_none());
        for bad in [
            doc! {"value":{}},
            doc! {"personal_inventory_source":false},
            doc! {"personal_inventory_source":"agent","value":null},
            doc! {"personal_inventory_source":"agent","value":{},"extra":1},
        ] {
            let bytes = bad.to_vec().unwrap();
            assert!(frame(RawDocument::from_bytes(&bytes).unwrap()).is_err());
        }
    }

    #[test]
    fn framed_agents_preserve_identity_checks_and_duplicate_rejection() {
        let agent = crate::store::agent_log_segments::mongo_tests::fixtures::agent();
        let mut row = crate::store::agents::agent_document(&agent).unwrap();
        let mut sources = Sources::default();
        let mut insert = |row: &Document| {
            let bytes = doc! {"value":row,"personal_inventory_source":"agent"}
                .to_vec()
                .unwrap();
            let (kind, value) = frame(RawDocument::from_bytes(&bytes).unwrap()).unwrap();
            sources.insert(kind, value.unwrap(), 1, &mut |_, _| {
                panic!("unexpected evidence")
            })
        };
        insert(&row).unwrap();
        assert!(insert(&row).is_err());
        row.insert("owner", "another");
        let bytes = row.to_vec().unwrap();
        assert!(Sources::default()
            .insert(
                "agent",
                RawDocument::from_bytes(&bytes).unwrap(),
                1,
                &mut |_, _| panic!("unexpected evidence")
            )
            .is_err());
        assert_eq!(sources.agents.get(agent.id.as_str()), Some(&agent));
    }
}
