//! Complete source decoders are reused once per resource per snapshot.
use super::*;
use crate::store::{
    agent_reads::read_list_agent, resource_access::records, sandboxes::read_list_sandbox,
    workspaces::read_list_workspace, worktrees::read_list_worktree,
};
use layer2_core::{
    resource_access::{ResourceLineage, ResourcePolicyRecord, ResourceSelector, ResourceTarget},
    sandbox::{Sandbox, Workspace, Worktree},
};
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
// Parent IDs are hints. Drop each BSON envelope after decoding, but surface
// its validation result only if a current Agent actually uses this parent.
type Parents<T> = BTreeMap<String, Result<T, ResourceAccessStoreError>>;

#[derive(Default)]
pub(super) struct Sources {
    agents: BTreeMap<String, Agent>,
    trees: Parents<Worktree>,
    workspaces: Parents<Workspace>,
    sandboxes: Parents<Sandbox>,
    policies: Parents<ResourcePolicyRecord>,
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
            let id = raw
                .get_str("_id")
                .map_err(|_| ResourceAccessStoreError::Corrupt)?;
            let tree =
                read_list_worktree(raw.as_bytes()).map_err(|_| ResourceAccessStoreError::Corrupt);
            return insert(&mut self.trees, id.to_owned(), tree, max_rows);
        }
        if kind == "policy" {
            let id = raw
                .get_str("_id")
                .map_err(|_| ResourceAccessStoreError::Corrupt)?;
            let policy = records::read_list_policy(raw.as_bytes());
            return insert(&mut self.policies, id.to_owned(), policy, max_rows);
        }
        let mut document: Document =
            tracing::debug_span!(target: "cma.agent_inventory", "bson_decode")
                .in_scope(|| mongodb::bson::deserialize_from_slice(raw.as_bytes()))
                .map_err(|_| ResourceAccessStoreError::Corrupt)?;
        let id = || {
            document
                .get_str("_id")
                .map(str::to_owned)
                .map_err(|_| ResourceAccessStoreError::Corrupt)
        };
        let _span = tracing::debug_span!(target: "cma.agent_inventory", "record_decode").entered();
        match kind {
            "workspace" => insert(
                &mut self.workspaces,
                id()?,
                read_list_workspace(&mut document).map_err(|_| ResourceAccessStoreError::Corrupt),
                max_rows,
            ),
            "sandbox" => insert(
                &mut self.sandboxes,
                id()?,
                read_list_sandbox(&mut document).map_err(|_| ResourceAccessStoreError::Corrupt),
                max_rows,
            ),
            "share" => insert(
                &mut self.shares,
                id()?,
                document,
                max_rows * (MAX_ACTIVE_RESOURCE_SHARES + 1),
            ),
            _ => consume(kind, document),
        }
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
            trees,
            workspaces,
            sandboxes,
            policies,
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
        let mut rows = Vec::with_capacity(agents.len());
        for (_, agent) in agents {
            let tree = parent(&trees, agent.worktree_id.as_str())?;
            let workspace = parent(&workspaces, agent.workspace_id.as_str())?;
            let key = agent.sandbox_id.as_str();
            if let Some(orphaned) = orphaned.as_deref_mut() {
                if !sandboxes.contains_key(key) {
                    if policies.contains_key(key)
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
            let sandbox = parent(&sandboxes, key)?;
            let policy = policies.get(key).cloned().transpose()?;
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

fn parent<T: Clone>(parents: &Parents<T>, id: &str) -> Result<T, ResourceAccessStoreError> {
    parents
        .get(id)
        .cloned()
        .unwrap_or(Err(ResourceAccessStoreError::Corrupt))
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
        let expected = crate::store::sandbox_mongo_integration_tests::sandbox("sbx_shared");
        let document = crate::store::sandboxes::sandbox_document(&expected, 0).unwrap();
        let mut sources = Sources::default();
        add(&mut sources, "sandbox", &document, 1).unwrap();
        assert_eq!(
            sources.sandboxes.get("sbx_shared"),
            Some(&Ok(expected.clone()))
        );
        for _ in 0..2 {
            assert_eq!(parent(&sources.sandboxes, "sbx_shared").unwrap(), expected);
        }
        assert!(add(&mut sources, "sandbox", &document, 1).is_err());
        assert!(add(&mut Sources::default(), "sandbox", &document, 0).is_err());
    }

    fn add(
        sources: &mut Sources,
        kind: &str,
        document: &Document,
        limit: usize,
    ) -> Result<(), ResourceAccessStoreError> {
        let bytes = document.to_vec().unwrap();
        sources.insert(
            kind,
            RawDocument::from_bytes(&bytes).unwrap(),
            limit,
            &mut |_, _| panic!("unexpected evidence"),
        )
    }

    #[test]
    fn stale_parent_errors_are_retained_but_only_selected_rows_fail() {
        let mut sources = Sources::default();
        for kind in ["workspace", "sandbox", "worktree", "policy"] {
            add(&mut sources, kind, &doc! {"_id":"stale"}, 1).unwrap();
            assert!(add(&mut Sources::default(), kind, &doc! {}, 1).is_err());
        }
        assert_eq!(
            parent(&sources.trees, "stale"),
            Err(ResourceAccessStoreError::Corrupt)
        );
        assert_eq!(
            parent(&sources.workspaces, "stale"),
            Err(ResourceAccessStoreError::Corrupt)
        );
        assert_eq!(
            parent(&sources.sandboxes, "stale"),
            Err(ResourceAccessStoreError::Corrupt)
        );
        assert!(sources.sandboxes.contains_key("stale"));
        assert!(sources.policies.get("stale").unwrap().is_err());
        assert!(sources.page(None).unwrap().is_empty());
    }

    fn tree() -> Worktree {
        let agent = crate::store::agent_log_segments::mongo_tests::fixtures::agent();
        Worktree {
            id: agent.worktree_id,
            workspace_id: agent.workspace_id,
            sandbox_id: agent.sandbox_id,
            owner: agent.owner,
            name: "tree".into(),
            path: "/test/tree".into(),
            branch: "test".into(),
            base_commit: "abc123".into(),
            status: layer2_core::sandbox::WorktreeStatus::Ready,
            agent_id: Some(agent.id),
            revision: 1,
        }
    }

    #[test]
    fn corrupt_sandbox_cannot_be_released_as_a_missing_parent() {
        use crate::store::sandbox_mongo_integration_tests::{ready_workspace, sandbox};
        let agent = crate::store::agent_log_segments::mongo_tests::fixtures::agent();
        let mut sb = sandbox(agent.sandbox_id.as_str());
        sb.owner = agent.owner.clone();
        let ws = ready_workspace(&sb, agent.workspace_id.as_str(), "test");
        let mut row = crate::store::sandboxes::sandbox_document(&sb, 0).unwrap();
        row.insert("channel_retirement_finalization", doc! {});
        for present in [false, true] {
            let mut sources = Sources::captured(std::slice::from_ref(&agent));
            sources.workspaces.insert(ws.id.to_string(), Ok(ws.clone()));
            sources
                .trees
                .insert(agent.worktree_id.to_string(), Ok(tree()));
            if present {
                add(&mut sources, "sandbox", &row, 1).unwrap();
            }
            let mut omitted = Vec::new();
            let page = sources.page(Some(&mut omitted));
            if present {
                assert_eq!(page, Err(ResourceAccessStoreError::Corrupt));
                assert!(omitted.is_empty());
            } else {
                assert!(page.unwrap().is_empty());
                assert_eq!(omitted.len(), 1);
            }
        }
    }

    #[test]
    fn framed_worktrees_keep_point_read_checks_and_row_limits() {
        use crate::store::worktrees::{read_worktree, worktree_document};
        let tree = tree();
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
