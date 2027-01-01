//! Bounded ownership discovery cached for one resumable cohort.
use super::{
    catalog::InventorySet as Set,
    ownership_rules::{
        cache_protected_root, empty_snapshot_fold, finish_snapshot_fold, inventory_root_reads,
        keep_unprotected, live_owner_read, live_refresh_lineage, observe_snapshot,
        owner_protection, refresh_followups, refresh_sources, root_protection, row_protection,
        sidecar_owner_read, sidecar_refresh_lineage, snapshot_owner, unprotected_root_ids,
        LiveRefreshLineage, ProtectionSeed, RootId, RootProtection, RowProtection, SnapshotFailure,
        SnapshotObservation, SnapshotOwner,
    },
    refresh_protection_rules::{
        new_refresh_protection, record_refresh_protection, refresh_revalidation_roots, RefreshHold,
        RefreshProtectionFold,
    },
    Error, Target,
};
use futures_util::TryStreamExt;
use layer2_core::account_deletion::ErasureInventory;
use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};
use std::collections::{BTreeMap, BTreeSet};
#[path = "history.rs"]
mod history;
pub(super) use history::discover_usage_projections;
#[path = "context_inventory.rs"]
mod inventory;
use inventory::rows;
const PAGE: i64 = 500;
const MAX_IDS: usize = 20_000;
const MAX_ID_BYTES: usize = 512 * 1024;
pub(super) use super::ownership_rules::MAX_LIVE_SNAPSHOT_BYTES;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Context {
    pub subject: String,
    pub sets: BTreeMap<Set, BTreeSet<String>>,
    pub protected: BTreeSet<String>,
    #[serde(default)]
    pub organization_sandboxes: BTreeSet<String>,
    protected_sets: BTreeMap<Set, BTreeSet<String>>,
    // The cursor stores resource IDs, never stale lease/key authority snapshots.
    #[serde(skip)]
    pub sandboxes: Vec<Document>,
    /// Confirmed again before each effects page and never persisted in the cursor.
    #[serde(skip)]
    pub sandbox_claim: Option<Document>,
    /// Share IDs on personal Sandboxes, re-read on every refresh and never
    /// persisted. Resource-execution evidence names shares only by ID (#3296).
    #[serde(skip)]
    pub shares: BTreeSet<String>,
    /// Deterministic execution digests naming the subject, recomputed with the
    /// shares on every refresh and never persisted (#3296).
    #[serde(skip)]
    pub execution_digests: BTreeSet<String>,
}
impl Context {
    pub fn ids(&self, set: Set) -> Vec<String> {
        self.sets.get(&set).into_iter().flatten().cloned().collect()
    }
    pub fn inventory(&self) -> ErasureInventory {
        ErasureInventory {
            sandboxes: self.ids(Set::Sandboxes),
            workspaces: self.ids(Set::Workspaces),
            worktrees: self.ids(Set::Worktrees),
            agents: self.ids(Set::Agents),
            launches: self.ids(Set::Launches),
            bindings: self.ids(Set::Bindings),
            triggers: self.ids(Set::Triggers),
            documents: self.ids(Set::Documents),
            ..Default::default()
        }
    }
    // formal: core — Apply organization protection before reading lineage and use the retained ID membership. | BSON and BTreeSet | Traverse the existing lineage paths and pass the observed membership to the same rule. | store::account_erasure::ownership_rules::row_protection
    pub fn protects(&self, row: &Document) -> bool {
        let organization = super::identity_activity::sandbox_target(row)
            .is_some_and(|id| self.organization_sandboxes.contains(id));
        let seed = ProtectionSeed::OrganizationTarget(organization);
        match row_protection(seed, None) {
            RowProtection::Protect => true,
            RowProtection::ReadLineage => {
                let lineage: Vec<_> = super::selectors::PROTECTION_PATHS
                    .iter()
                    .flat_map(|path| super::selectors::strings(row, path))
                    .map(|id| self.protected.contains(id))
                    .collect();
                matches!(row_protection(seed, Some(&lineage)), RowProtection::Protect)
            }
            RowProtection::Unprotected => false,
        }
    }
    fn add(&mut self, set: Set, id: &str) -> Result<(), Error> {
        if id.is_empty() || id.len() > 4096 {
            return Err(
                Error::InvalidRecord("historical resource identity").attribute(&self.subject)
            );
        }
        self.sets.entry(set).or_default().insert(id.to_owned());
        Ok(())
    }
    // formal: core — Protect the observed ID and cache it for root revalidation only when the checked rule requires it. | BTreeSet | Apply both insertions to the same ID. | store::account_erasure::ownership_rules::cache_protected_root
    fn protect(&mut self, set: Set, id: &str) {
        self.protected.insert(id.to_owned());
        // Only roots are revalidated. Descendants are vetoed by their cached
        // identity without a duplicate cache or organization subtree traversal.
        if cache_protected_root(set) {
            self.protected_sets
                .entry(set)
                .or_default()
                .insert(id.to_owned());
        }
    }
    fn bounds(&self) -> Result<(), Error> {
        let values = self.sets.values();
        let (count, bytes) = values.flatten().fold((0_usize, 0_usize), |(n, bytes), id| {
            (n + 1, bytes + id.len())
        });
        if count > MAX_IDS {
            return Err(Error::capacity(
                &self.subject,
                "personal resource IDs",
                MAX_IDS,
            ));
        }
        if bytes > MAX_ID_BYTES {
            return Err(Error::capacity(
                &self.subject,
                "personal resource ID bytes",
                MAX_ID_BYTES,
            ));
        }
        Ok(())
    }
    // formal: core — Retain the checked unprotected entries of each actual inventory set. | BTreeSet | Both iteration and retention visit the entries in ascending order. | store::account_erasure::ownership_rules::keep_unprotected
    fn exclude_protected(&mut self) {
        for values in self.sets.values_mut() {
            let observed: Vec<_> = values
                .iter()
                .map(|id| self.protected.contains(id))
                .collect();
            let mut keep = keep_unprotected(&observed).into_iter();
            values.retain(|_| {
                keep.next()
                    .expect("one retention decision per inventory member")
            });
        }
    }
    /// New durable inventory is a lower bound even after earlier pages finished.
    pub async fn merge_inventory(
        &mut self,
        db: &Database,
        inventory: &ErasureInventory,
    ) -> Result<bool, Error> {
        let changed = inventory::merge(db, self, inventory).await?;
        if changed {
            self.refresh(db).await?;
            descendants(db, &mut self.sets, &self.subject).await?;
            self.refresh(db).await?;
        }
        self.bounds()?;
        Ok(changed)
    }

    pub async fn discover_live_sandboxes(&mut self, db: &Database) -> Result<bool, Error> {
        let live = rows(
            db,
            "sandboxes",
            doc! {"owner": &self.subject},
            &self.subject,
        )
        .await?;
        let sandboxes = live
            .iter()
            .map(|row| {
                row.get_str("_id")
                    .map(str::to_owned)
                    .map_err(|_| Error::InvalidRecord("sandboxes").attribute(&self.subject))
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.merge_inventory(
            db,
            &ErasureInventory {
                sandboxes,
                ..Default::default()
            },
        )
        .await
    }
    /// Revalidate known authority without repeating owner/history discovery.
    // formal: core — Finish the checked read fold before choosing live snapshots and personal follow-up reads. | MongoDB and BSON | The fold is applied before proceeding, including when a read returns an error. | store::account_erasure::refresh_protection_rules::record_refresh_protection
    pub async fn refresh(&mut self, db: &Database) -> Result<(), Error> {
        let current = {
            let mut protection = RefreshProtection::new(self);
            protection.read(db).await?
        };
        if let Some(current) = current {
            let personal = personal_snapshot_ids(&current, &self.protected);
            drop(current);
            self.sandboxes = live_snapshots(db, &personal, &self.subject).await?;
        } else {
            self.sandboxes.clear();
        }
        self.exclude_protected();
        let followups = refresh_followups();
        let launches: Vec<_> = self
            .ids(followups.launches)
            .into_iter()
            .map(layer2_core::LaunchId)
            .collect();
        let subject = layer2_core::SubjectId::new(self.subject.clone());
        self.execution_digests =
            layer2_core::resource_access::execution::subject_execution_digests(&subject, &launches)
                .map_err(|_| Error::InvalidRecord("resource execution identity digest"))?
                .into_iter()
                .collect();
        self.shares.clear();
        let personal = self.ids(followups.share_parents);
        if !personal.is_empty() {
            let filter = doc! {(followups.share_parent_field):{"$in":personal}};
            for row in rows(db, followups.share_collection, filter, &self.subject).await? {
                if let Ok(id) = row.get_str("_id") {
                    self.shares.insert(id.to_owned());
                }
            }
        }
        self.bounds()
    }
}

/// Applies all observed protections even if a read fails or refresh is cancelled.
struct RefreshProtection<'a> {
    context: &'a mut Context,
    fold: RefreshProtectionFold,
}

impl<'a> RefreshProtection<'a> {
    // formal: no decision — Begin the checked fold for the caller's account context.
    fn new(context: &'a mut Context) -> Self {
        Self {
            context,
            fold: new_refresh_protection(),
        }
    }

    // formal: core — Submit the actual identity with its checked root-cache classification. | HashSet | Record the observation in the current fold. | store::account_erasure::refresh_protection_rules::record_refresh_protection
    fn record(&mut self, set: Set, id: &str) {
        record_refresh_protection(
            &mut self.fold,
            RefreshHold::Resource {
                id,
                cache_root: cache_protected_root(set),
            },
        );
    }

    // formal: core — Record every actual stored identity under the checked lineage path. | BSON | Preserve the path plan and pass every extracted ID to the protection fold. | store::account_erasure::refresh_protection_rules::record_refresh_protection
    fn record_paths(&mut self, row: &Document, paths: &[(Set, &str)]) {
        for &(kind, path) in paths {
            for id in super::selectors::strings(row, path) {
                self.record(kind, id);
            }
        }
    }

    // formal: core — Revalidate the current Sandbox inventory plus every cached or newly protected root. | BTreeSet | Pass both stored Sandbox sets and the actual refresh fold to the membership rule before sorting the proven result. | store::account_erasure::refresh_protection_rules::refresh_revalidation_roots
    fn revalidation_ids(&self) -> Vec<String> {
        let inventory: Vec<_> = self
            .context
            .sets
            .get(&Set::Sandboxes)
            .into_iter()
            .flatten()
            .collect();
        let cached: Vec<_> = self
            .context
            .protected_sets
            .get(&Set::Sandboxes)
            .into_iter()
            .flatten()
            .collect();
        refresh_revalidation_roots(&inventory, &cached, &self.fold)
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .cloned()
            .collect()
    }

    // formal: core — Submit every live, sidecar and Sandbox protection to the checked fold in read order. | MongoDB and BSON | Preserve the first error and use the observed ownership, projected lineage and actual stored IDs. | store::account_erasure::refresh_protection_rules::record_refresh_protection
    async fn read(&mut self, db: &Database) -> Result<Option<Vec<Document>>, Error> {
        let sources = refresh_sources();
        for set in sources.live {
            let ids = self.context.ids(set);
            if ids.is_empty() {
                continue;
            }
            let read = live_owner_read(set).ok_or_else(|| {
                Error::InvalidRecord("inventory class").attribute(&self.context.subject)
            })?;
            for row in rows(
                db,
                read.collection,
                doc! {"_id":{"$in":ids}},
                &self.context.subject,
            )
            .await?
            {
                let owners = inventory::live_owners(&row, &read);
                let protected =
                    owner_protection(&self.context.subject, &owners, read.require_owner);
                match live_refresh_lineage(protected) {
                    LiveRefreshLineage::Protect(paths) => {
                        if let Ok(id) = row.get_str("_id") {
                            self.record(set, id);
                        }
                        self.record_paths(&row, &paths);
                    }
                    LiveRefreshLineage::DiscoverSandboxParents(paths) => {
                        for path in paths {
                            for id in super::selectors::strings(&row, path) {
                                self.context.add(Set::Sandboxes, id)?;
                            }
                        }
                    }
                }
            }
            self.context.bounds()?;
        }
        // Sidecar ownership survives the aggregate's ordinary purge. It vetoes
        // stale inventory exactly as a live root does.
        for set in sources.sidecars {
            let ids = self.context.ids(set);
            if ids.is_empty() {
                continue;
            }
            let read = sidecar_owner_read(set, &[]).ok_or_else(|| {
                Error::InvalidRecord("inventory sidecar").attribute(&self.context.subject)
            })?;
            let requested: Vec<_> = ids.iter().map(String::as_str).collect();
            let filter = inventory::sidecar_filter(&read.ids, &requested);
            for row in rows(db, read.collection, filter, &self.context.subject).await? {
                let owners = super::selectors::strings(&row, read.owner_path);
                let protected = owner_protection(&self.context.subject, &owners, false);
                if let Some(paths) = sidecar_refresh_lineage(protected) {
                    for id in inventory::sidecar_keys(&row, &read.ids) {
                        self.record(set, id);
                    }
                    self.record_paths(&row, &paths);
                }
            }
        }
        let ids = self.revalidation_ids();
        if ids.is_empty() {
            return Ok(None);
        }
        let [(policy_collection, policy_owner), (sandbox_collection, sandbox_owner)] =
            inventory_root_reads();
        for row in rows(
            db,
            policy_collection,
            doc! {"_id":{"$in":&ids}},
            &self.context.subject,
        )
        .await?
        {
            let plan = root_protection(
                &self.context.subject,
                row.get_str("owner_kind").ok(),
                row.get_str(policy_owner).ok(),
            );
            if let Ok(id) = row.get_str("_id") {
                match plan {
                    RootProtection::Organization => {
                        record_refresh_protection(
                            &mut self.fold,
                            RefreshHold::OrganizationSandbox(id),
                        );
                    }
                    RootProtection::Foreign => self.record(Set::Sandboxes, id),
                    RootProtection::Unprotected => {}
                }
            }
        }
        // Classify projected identities first. Foreign organization payloads
        // must never consume the deleting person's live snapshot budget.
        let current = rows(
            db,
            sandbox_collection,
            doc! {"_id":{"$in":&ids}},
            &self.context.subject,
        )
        .await?;
        for row in &current {
            if matches!(
                root_protection(&self.context.subject, None, row.get_str(sandbox_owner).ok()),
                RootProtection::Foreign
            ) {
                if let Ok(id) = row.get_str("_id") {
                    self.record(Set::Sandboxes, id);
                }
            }
        }
        Ok(Some(current))
    }
}

impl Drop for RefreshProtection<'_> {
    // formal: core — Apply the accumulated protection sets to the saved context. | HashSet and BTreeSet | Union the exact sets and preserve an absent root-cache entry when the fold observed no root. | store::account_erasure::refresh_protection_rules::record_refresh_protection
    fn drop(&mut self) {
        self.context.protected.extend(self.fold.protected.drain());
        self.context
            .organization_sandboxes
            .extend(self.fold.organizations.drain());
        if !self.fold.roots.is_empty() {
            self.context
                .protected_sets
                .entry(Set::Sandboxes)
                .or_default()
                .extend(self.fold.roots.drain());
        }
    }
}

#[cfg(test)]
pub(super) async fn load(db: &Database, target: &Target<'_>) -> Result<Context, Error> {
    load_cohort(db, std::slice::from_ref(target))
        .await?
        .pop()
        .ok_or(Error::InvalidRecord("erasure target"))
}

#[cfg(test)]
pub(super) async fn load_cohort(
    db: &Database,
    targets: &[Target<'_>],
) -> Result<Vec<Context>, Error> {
    let receipt = super::optional::inspect(db, Some(false), Some(false)).await?;
    load_cohort_with_receipt(db, targets, &receipt).await
}

pub(super) async fn load_cohort_with_receipt(
    db: &Database,
    targets: &[Target<'_>],
    receipt: &super::optional::Receipt,
) -> Result<Vec<Context>, Error> {
    super::indexes::ensure_with_receipt(db, receipt).await?;
    let mut contexts = Vec::new();
    for target in targets {
        let mut context = Context {
            subject: target.subject.as_str().into(),
            ..Default::default()
        };
        inventory::merge(db, &mut context, target.inventory).await?;
        let live = rows(
            db,
            "sandboxes",
            doc! {"owner":&context.subject},
            &context.subject,
        )
        .await?;
        for row in &live {
            context.add(
                Set::Sandboxes,
                row.get_str("_id")
                    .map_err(|_| Error::InvalidRecord("sandboxes").attribute(&context.subject))?,
            )?;
        }
        context.bounds()?;
        contexts.push(context);
    }
    if contexts.is_empty() {
        return Ok(contexts);
    }
    history::discover(db, &mut contexts, !receipt.usage_projections_absent).await?;
    for context in &mut contexts {
        context
            .refresh(db)
            .await
            .map_err(|error| error.attribute(&context.subject))?;
        descendants(db, &mut context.sets, &context.subject).await?;
        context.bounds()?;
        // Current ownership also fences inventoried/derived children when
        // their retained parent has already disappeared.
        context
            .refresh(db)
            .await
            .map_err(|error| error.attribute(&context.subject))?;
    }
    Ok(contexts)
}

async fn descendants(
    db: &Database,
    sets: &mut BTreeMap<Set, BTreeSet<String>>,
    subject: &str,
) -> Result<(), Error> {
    for (name, set, field, parent) in [
        ("workspaces", Set::Workspaces, "sandbox_id", Set::Sandboxes),
        ("worktrees", Set::Worktrees, "sandbox_id", Set::Sandboxes),
        ("agents", Set::Agents, "sandbox_id", Set::Sandboxes),
        ("worktrees", Set::Worktrees, "workspace_id", Set::Workspaces),
        ("agents", Set::Agents, "workspace_id", Set::Workspaces),
        ("agents", Set::Agents, "worktree_id", Set::Worktrees),
    ] {
        let parents: Vec<_> = sets.get(&parent).into_iter().flatten().cloned().collect();
        if parents.is_empty() {
            continue;
        }
        for row in rows(db, name, doc! {field:{"$in":parents}}, subject).await? {
            if let Ok(id) = row.get_str("_id") {
                sets.entry(set).or_default().insert(id.to_owned());
            }
        }
        let ids = sets.values().flatten();
        if ids.clone().count() > MAX_IDS || ids.map(String::len).sum::<usize>() > MAX_ID_BYTES {
            return Err(Error::capacity(subject, "personal resource IDs", MAX_IDS));
        }
    }
    Ok(())
}

pub(super) fn history_indexes() -> Vec<(&'static str, &'static str)> {
    history::indexes()
}

#[cfg(test)]
#[test]
fn refresh_starts_without_new_protections() {
    let mut context = Context::default();
    let protection = RefreshProtection::new(&mut context);
    assert!(protection.fold.protected.is_empty());
    assert!(protection.fold.roots.is_empty());
    assert!(protection.fold.organizations.is_empty());
    drop(protection);
    assert!(!context.protected_sets.contains_key(&Set::Sandboxes));
}

#[cfg(test)]
#[test]
fn refresh_revalidation_keeps_all_root_sources_in_order() {
    let mut context = Context::default();
    let mut protection = RefreshProtection::new(&mut context);
    assert!(protection.revalidation_ids().is_empty());

    protection.record(Set::Agents, "agent");
    protection.record(Set::Sandboxes, "sidecar-only");
    assert_eq!(protection.revalidation_ids(), ["sidecar-only"]);

    protection.context.sets.insert(
        Set::Sandboxes,
        BTreeSet::from(["inventory-only".into(), "overlap".into()]),
    );
    protection.context.protect(Set::Sandboxes, "cached-only");
    protection.context.protect(Set::Sandboxes, "overlap");
    protection.record(Set::Sandboxes, "overlap");
    assert_eq!(
        protection.revalidation_ids(),
        ["cached-only", "inventory-only", "overlap", "sidecar-only"],
    );
}

#[cfg(test)]
#[test]
fn refresh_protection_uses_new_roots_and_flushes_on_early_return() {
    fn read_then_fail(context: &mut Context) -> Result<(), &'static str> {
        let mut protection = RefreshProtection::new(context);
        protection.record(Set::Agents, "live-agent");
        protection.record(Set::Sandboxes, "sidecar-root");
        assert_eq!(
            protection.revalidation_ids(),
            ["cached-root", "personal-root", "sidecar-root"],
        );
        record_refresh_protection(
            &mut protection.fold,
            RefreshHold::OrganizationSandbox("policy-root"),
        );
        protection.record(Set::Sandboxes, "last-foreign");
        Err("later read failed")
    }

    let mut context = Context::default();
    context.protect(Set::Sandboxes, "cached-root");
    context
        .sets
        .entry(Set::Sandboxes)
        .or_default()
        .insert("personal-root".to_owned());
    assert_eq!(read_then_fail(&mut context), Err("later read failed"));
    assert_eq!(
        context.protected,
        BTreeSet::from([
            "cached-root".into(),
            "live-agent".into(),
            "sidecar-root".into(),
            "policy-root".into(),
            "last-foreign".into(),
        ]),
    );
    assert_eq!(
        context.protected_sets[&Set::Sandboxes],
        BTreeSet::from([
            "cached-root".into(),
            "sidecar-root".into(),
            "policy-root".into(),
            "last-foreign".into(),
        ]),
    );
    assert_eq!(
        context.organization_sandboxes,
        BTreeSet::from(["policy-root".into()]),
    );
}

#[cfg(test)]
#[test]
fn cancelling_refresh_retains_observed_protection() {
    use std::{
        future::{pending, Future},
        task::{Context as TaskContext, Waker},
    };

    let mut context = Context::default();
    let mut read = Box::pin(async {
        let mut protection = RefreshProtection::new(&mut context);
        protection.record(Set::Sandboxes, "observed-root");
        pending::<()>().await;
    });
    let mut task = TaskContext::from_waker(Waker::noop());
    assert!(read.as_mut().poll(&mut task).is_pending());
    drop(read);
    assert_eq!(context.protected, BTreeSet::from(["observed-root".into()]));
    assert_eq!(context.protected_sets[&Set::Sandboxes], context.protected);
}

#[cfg(test)]
#[test]
fn refresh_lineage_keeps_both_projected_sandbox_and_agent_paths() {
    // This fixture exercises path extraction with synthetic BSON. The refresh
    // cursor projects the nested Agent ID.
    let row = doc! {
        "sandbox_id": "outer-sandbox",
        "workspace_id": "outer-workspace",
        "worktree_id": "outer-worktree",
        "agent_id": "outer-agent",
        "record": {
            "sandbox_id": "inner-sandbox",
            "workspace_id": "inner-workspace",
            "worktree_id": "inner-worktree",
            "agent_id": "inner-agent",
        },
    };
    let mut live = Context::default();
    let LiveRefreshLineage::Protect(live_paths) = live_refresh_lineage(true) else {
        panic!("Foreign live rows protect their lineage");
    };
    RefreshProtection::new(&mut live).record_paths(&row, &live_paths);
    assert_eq!(
        live.protected,
        [
            "outer-sandbox",
            "inner-sandbox",
            "outer-workspace",
            "outer-worktree"
        ]
        .map(str::to_owned)
        .into_iter()
        .collect(),
    );

    let mut sidecar = Context::default();
    RefreshProtection::new(&mut sidecar)
        .record_paths(&row, &sidecar_refresh_lineage(true).unwrap());
    assert_eq!(
        sidecar.protected,
        [
            "outer-sandbox",
            "inner-sandbox",
            "outer-agent",
            "inner-agent",
            "inner-workspace",
            "inner-worktree"
        ]
        .map(str::to_owned)
        .into_iter()
        .collect(),
    );
    assert_eq!(
        live.protected_sets.get(&Set::Sandboxes),
        sidecar.protected_sets.get(&Set::Sandboxes),
    );
}

#[cfg(test)]
#[test]
fn refresh_final_inventory_excludes_every_protected_id_and_caches_only_roots() {
    let mut context = Context {
        sets: BTreeMap::from([
            (
                Set::Sandboxes,
                ["a", "b", "c", "d", "e"]
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
            ),
            (
                Set::Launches,
                ["a", "another-launch", "e"]
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
            ),
        ]),
        ..Default::default()
    };
    context.protect(Set::Agents, "a");
    context.protect(Set::Sandboxes, "c");
    context.protect(Set::Launches, "e");

    context.exclude_protected();
    assert_eq!(context.ids(Set::Sandboxes), ["b", "d"]);
    assert_eq!(context.ids(Set::Launches), ["another-launch"]);
    assert_eq!(
        context.protected_sets,
        BTreeMap::from([(Set::Sandboxes, BTreeSet::from(["c".to_owned()]))]),
    );
}

// formal: core — Select full snapshot IDs from the projected live rows and actual protected-set membership. | BSON and BTreeSet | Forward each projected ID and its membership in scan order. | store::account_erasure::ownership_rules::unprotected_root_ids
fn personal_snapshot_ids(current: &[Document], protected: &BTreeSet<String>) -> Vec<String> {
    let observations: Vec<_> = current
        .iter()
        .map(|row| {
            let id = row.get_str("_id").ok();
            RootId {
                id,
                protected: id.is_some_and(|id| protected.contains(id)),
            }
        })
        .collect();
    unprotected_root_ids(&observations)
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
#[test]
fn snapshot_ids_keep_only_projected_unprotected_roots_in_order() {
    let current = [
        doc! {"_id": "first"},
        doc! {"_id": "protected"},
        doc! {"_id": ["invalid"]},
        doc! {"owner": "without-id"},
        doc! {"_id": "last"},
    ];
    let protected = BTreeSet::from(["protected".to_owned(), "unseen".to_owned()]);
    assert_eq!(
        personal_snapshot_ids(&current, &protected),
        ["first", "last"],
    );
}

// formal: core — Start the checked snapshot fold, submit each cursor observation once in order, and return its retained rows or first error. | MongoDB and BSON | Preserve the cursor order and map the typed refusal to the existing attributed error. | store::account_erasure::ownership_rules::observe_snapshot
async fn live_snapshots(
    db: &Database,
    ids: &[String],
    subject: &str,
) -> Result<Vec<Document>, Error> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut cursor = crate::store::durability::majority_collection::<Document>(db, "sandboxes")
        .find(doc! {"_id":{"$in":ids}})
        .batch_size(PAGE as u32)
        .await?;
    let mut fold = empty_snapshot_fold();
    while let Some(row) = cursor.try_next().await? {
        let observation = snapshot_observation(subject, row);
        observe_snapshot(&mut fold, observation).map_err(|failure| match failure {
            SnapshotFailure::InvalidRecord => Error::InvalidRecord("sandboxes").attribute(subject),
            SnapshotFailure::Capacity => Error::capacity(
                subject,
                "live Sandbox snapshot bytes",
                MAX_LIVE_SNAPSHOT_BYTES,
            ),
        })?;
    }
    Ok(finish_snapshot_fold(fold))
}

// formal: core — Translate the actual scalar owner and BSON encoding into one snapshot fold observation. | BSON | Serialize only the row with the checked personal-owner verdict and forward its actual encoded length. | store::account_erasure::ownership_rules::snapshot_owner
fn snapshot_observation(subject: &str, row: Document) -> SnapshotObservation<Document> {
    match live_snapshot_owner(subject, &row) {
        SnapshotOwner::Malformed => SnapshotObservation::InvalidRecord,
        SnapshotOwner::Foreign => SnapshotObservation::Foreign,
        SnapshotOwner::Personal => match mongodb::bson::serialize_to_vec(&row) {
            Ok(encoded) => SnapshotObservation::Personal {
                row,
                encoded: encoded.len(),
            },
            Err(_) => SnapshotObservation::InvalidRecord,
        },
    }
}

// formal: core — Pass the real scalar owner or malformed observation to the checked snapshot owner rule. | BSON | Read the full row's owner field. | store::account_erasure::ownership_rules::snapshot_owner
fn live_snapshot_owner(subject: &str, row: &Document) -> SnapshotOwner {
    snapshot_owner(subject, row.get_str("owner").ok())
}

#[cfg(test)]
#[test]
fn full_snapshot_rechecks_the_actual_scalar_owner() {
    for malformed in [doc! {}, doc! {"owner": ["member"]}, doc! {"owner": null}] {
        assert!(matches!(
            live_snapshot_owner("member", &malformed),
            SnapshotOwner::Malformed,
        ));
    }
    assert!(matches!(
        live_snapshot_owner("member", &doc! {"owner":"another"}),
        SnapshotOwner::Foreign,
    ));
    assert!(matches!(
        live_snapshot_owner("member", &doc! {"owner":"member"}),
        SnapshotOwner::Personal,
    ));
}

#[cfg(test)]
#[test]
fn snapshot_fold_uses_real_bson_lengths_only_for_personal_rows() {
    let first = doc! {"_id": "first", "owner": "member"};
    let last = doc! {"_id": "last", "owner": "member"};
    let foreign = doc! {
        "_id": "foreign",
        "owner": "another",
        "payload": "x".repeat(MAX_LIVE_SNAPSHOT_BYTES),
    };
    let malformed = doc! {"_id": "malformed", "owner": ["member"]};
    let invalid_encoding = doc! {"owner": "member", "broken\0key": "value"};
    assert!(mongodb::bson::serialize_to_vec(&invalid_encoding).is_err());

    let mut fold = empty_snapshot_fold();
    for row in [foreign.clone(), first.clone(), foreign, last.clone()] {
        assert_eq!(
            observe_snapshot(&mut fold, snapshot_observation("member", row)),
            Ok(())
        );
    }
    for row in [malformed, invalid_encoding] {
        assert_eq!(
            observe_snapshot(&mut fold, snapshot_observation("member", row)),
            Err(SnapshotFailure::InvalidRecord),
        );
    }
    assert_eq!(finish_snapshot_fold(fold), [first, last]);
}

pub(super) fn value<'a>(row: &'a Document, path: &str) -> Option<&'a Bson> {
    let mut parts = path.split('.');
    let mut value = row.get(parts.next()?)?;
    for part in parts {
        value = value.as_document()?.get(part)?;
    }
    Some(value)
}
