//! Complete source decoders are reused once per resource per snapshot.
use super::*;
use crate::store::{
    agent_reads::read_list_agent, resource_access::records, sandboxes::read_list_sandbox,
    workspaces::read_list_workspace, worktrees::read_list_worktree,
};
use layer2_core::resource_access::{ResourceLineage, ResourceSelector, ResourceTarget};
use mongodb::bson::{RawBsonRef, RawDocument, RawDocumentBuf};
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
    trees: BTreeMap<String, RawDocumentBuf>,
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
            return insert(&mut self.agents, agent.id.to_string(), agent, max_rows);
        }
        if kind == "worktree" {
            // Candidate IDs can be stale. Only decode parents used by this snapshot.
            let id = raw
                .get_str("_id")
                .map_err(|_| ResourceAccessStoreError::Corrupt)?;
            return insert(&mut self.trees, id.to_owned(), raw.to_owned(), max_rows);
        }
        let document: Document = tracing::debug_span!(target: "cma.agent_inventory", "bson_decode")
            .in_scope(|| mongodb::bson::deserialize_from_slice(raw.as_bytes()))
            .map_err(|_| ResourceAccessStoreError::Corrupt)?;
        let (map, limit) = match kind {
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
        insert(map, id, document, limit)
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
            trees: mut source_trees,
            workspaces: mut source_workspaces,
            sandboxes: mut source_sandboxes,
            policies: mut source_policies,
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
            let tree = cached(
                &mut trees,
                &mut source_trees,
                agent.worktree_id.as_str(),
                |d| read_list_worktree(d.as_bytes()).map_err(|_| ResourceAccessStoreError::Corrupt),
            )?;
            let workspace = cached(
                &mut workspaces,
                &mut source_workspaces,
                agent.workspace_id.as_str(),
                |d| read_list_workspace(d).map_err(|_| ResourceAccessStoreError::Corrupt),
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
                &mut source_sandboxes,
                agent.sandbox_id.as_str(),
                |d| read_list_sandbox(d).map_err(|_| ResourceAccessStoreError::Corrupt),
            )?;
            let policy = source_policies
                .contains_key(agent.sandbox_id.as_str())
                .then(|| {
                    cached(
                        &mut policies,
                        &mut source_policies,
                        agent.sandbox_id.as_str(),
                        |d| records::read_policy(d),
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
fn insert<T>(
    map: &mut BTreeMap<String, T>,
    id: String,
    value: T,
    limit: usize,
) -> Result<(), ResourceAccessStoreError> {
    if map.insert(id, value).is_some() || map.len() > limit {
        return Err(ResourceAccessStoreError::Corrupt);
    }
    Ok(())
}

fn cached<T: Clone, S>(
    cache: &mut BTreeMap<String, T>,
    source: &mut BTreeMap<String, S>,
    id: &str,
    decode: impl FnOnce(&mut S) -> Result<T, ResourceAccessStoreError>,
) -> Result<T, ResourceAccessStoreError> {
    if let Some(record) = cache.get(id) {
        return Ok(record.clone());
    }
    let record = decode(
        source
            .get_mut(id)
            .ok_or(ResourceAccessStoreError::Corrupt)?,
    )?;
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
    fn shared_parent_is_decoded_once_and_stays_present_for_lineage_checks() {
        let expected = doc! {"work": {}};
        let mut rows = BTreeMap::from([(
            "shared".to_owned(),
            doc! {"document_schema_version": 1_i64, "record": &expected},
        )]);
        let mut cache = BTreeMap::new();
        for _ in 0..2 {
            let parent: Document = cached(&mut cache, &mut rows, "shared", |row| {
                crate::store::work_schema::take_record(row)
                    .map_err(|_| ResourceAccessStoreError::Corrupt)
            })
            .unwrap();
            assert_eq!(parent, expected);
            assert!(rows.contains_key("shared"));
        }
    }

    #[test]
    fn framed_worktrees_keep_point_read_checks_and_row_limits() {
        use crate::store::worktrees::{read_worktree, worktree_document};
        use layer2_core::sandbox::{Worktree, WorktreeStatus};

        let agent = crate::store::agent_log_segments::mongo_tests::fixtures::agent();
        let tree = Worktree {
            id: agent.worktree_id,
            workspace_id: agent.workspace_id,
            sandbox_id: agent.sandbox_id,
            owner: agent.owner,
            name: "tree".into(),
            path: "/test/tree".into(),
            branch: "test".into(),
            base_commit: "abc123".into(),
            status: WorktreeStatus::Ready,
            agent_id: Some(agent.id),
            revision: 1,
        };
        let mut row = worktree_document(&tree).unwrap();
        for version in [mongodb::bson::Bson::Int32(1), mongodb::bson::Bson::Int64(1)] {
            row.insert("document_schema_version", version);
            assert_eq!(read_worktree(&row).unwrap(), tree);
            assert_eq!(read_list_worktree(&row.to_vec().unwrap()).unwrap(), tree);
        }
        for field in [
            "_id",
            "workspace_id",
            "sandbox_id",
            "owner",
            "name",
            "status",
            "revision",
            "record",
            "document_schema_version",
        ] {
            let mut bad = row.clone();
            bad.insert(field, "invalid");
            assert!(read_worktree(&bad).is_err(), "{field}");
            assert!(
                read_list_worktree(&bad.to_vec().unwrap()).is_err(),
                "{field}"
            );
        }
        let bytes = row.to_vec().unwrap();
        let raw = RawDocument::from_bytes(&bytes).unwrap();
        let mut sources = Sources::default();
        let mut insert = |limit| {
            sources.insert("worktree", raw, limit, &mut |_, _| {
                panic!("unexpected evidence")
            })
        };
        insert(1).unwrap();
        assert!(insert(1).is_err());
        assert!(Sources::default()
            .insert("worktree", raw, 0, &mut |_, _| {
                panic!("unexpected evidence")
            })
            .is_err());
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
