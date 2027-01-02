//! Persist one indexed reference page per invocation before any erasure effect.
use super::*;
use crate::store::account_erasure::profile_discovery_rules::{
    profile_charge, profile_external_roots, profile_page, profile_page_cursor, profile_projection,
    profile_sandbox_scope, profile_sources, ProfileBudget, ProfileCharge, ProfilePage,
    ProfilePageCursor, ProfileProjection,
};
use crate::store::account_erasure::profile_owner_rules::profile_owned_identity;
use crate::store::account_erasure::profile_walk_rules::{
    profile_retained_roots, project_profile_walk, walk_profile_graph, ProfilePinParent,
    ProfileWalkFault, ProfileWalkNode, ProfileWalkOwner, ProfileWalkPin,
};
use futures_util::TryStreamExt;
use mongodb::options::Hint;
use std::collections::BTreeMap;
#[path = "graph.rs"]
mod graph;

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(in crate::store::account_erasure) struct State {
    source: usize,
    owner_index: usize,
    after: Option<Bson>,
    // Tuple values keep the bounded ownership map compact in JSON and BSON.
    owners: BTreeMap<String, (String, u8)>,
    edges: BTreeMap<String, BTreeSet<String>>,
    roots: BTreeSet<String>,
    owned_counts: BTreeMap<String, usize>,
    links: BTreeMap<String, usize>,
}
pub(super) struct Retained {
    pub pins: BTreeSet<String>,
    pub owners: BTreeMap<String, String>,
}
impl State {
    // formal: core — Accumulate all checked owned roots from the retained references in this row. | BSON and BTreeMap | Keep every decoded pin with its own stored owner membership. | store::account_erasure::profile_walk_rules::profile_retained_roots
    fn collect_roots(&mut self, value: Option<&Bson>) -> Result<(), Error> {
        let mut found = BTreeSet::new();
        graph::collect(value, &mut found);
        let candidates: Vec<_> = found
            .iter()
            .map(|pin| {
                let owned = pin
                    .rsplit_once(':')
                    .is_some_and(|(id, _)| self.owners.contains_key(id));
                (pin.as_str(), owned)
            })
            .collect();
        self.roots.extend(
            profile_retained_roots(&candidates)
                .into_iter()
                .map(str::to_owned),
        );
        Ok(())
    }
    // formal: core — Walk the complete ordered graph and project every discovered revision and parent owner. | BTreeMap and BTreeSet | Project the full bitmap from walk_profile_graph in the same pin order and keep partial revisions before forwarding the first fault. | store::account_erasure::profile_walk_rules::project_profile_walk
    fn finish(&mut self) -> Result<Retained, Error> {
        let keys: Vec<_> = self
            .roots
            .iter()
            .chain(self.edges.values().flatten())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let pins: Vec<_> = keys
            .iter()
            .map(|&key| {
                let parent = match key.rsplit_once(':') {
                    None => ProfilePinParent::InvalidKey,
                    Some((id, _)) => match self.owners.get(id) {
                        Some((subject, kind)) => ProfilePinParent::Owned {
                            id,
                            subject,
                            kind: *kind,
                        },
                        None => ProfilePinParent::MissingOwner,
                    },
                };
                ProfileWalkPin { key, parent }
            })
            .collect();
        let nodes = keys
            .iter()
            .zip(&pins)
            .map(|(&key, pin)| {
                let owner = match pin.parent {
                    ProfilePinParent::InvalidKey => ProfileWalkOwner::InvalidKey,
                    ProfilePinParent::MissingOwner => ProfileWalkOwner::Missing,
                    ProfilePinParent::Owned { .. } => ProfileWalkOwner::Owned,
                };
                let children = self
                    .edges
                    .get(key)
                    .map(|children| {
                        children
                            .iter()
                            .map(|child| {
                                keys.binary_search(&child).map_err(|_| {
                                    Error::Store(
                                        "retained Profile graph index is incomplete".into(),
                                    )
                                })
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .transpose()?;
                Ok(ProfileWalkNode {
                    seed: self.roots.contains(key),
                    owner,
                    children,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let walk = walk_profile_graph(&nodes);
        let fault = match walk.fault {
            None => None,
            Some(ProfileWalkFault::InvalidPin) => Some(Error::Store("invalid retained pin".into())),
            Some(ProfileWalkFault::MissingOwner) => {
                Some(Error::Store("retained owner is missing".into()))
            }
            Some(ProfileWalkFault::MissingRevision(index)) => Some(match pins[index].parent {
                ProfilePinParent::Owned { subject, kind, .. } => {
                    Error::InvalidRecord(REVISIONS[usize::from(kind)]).attribute(subject)
                }
                ProfilePinParent::InvalidKey => Error::Store("invalid retained pin".into()),
                ProfilePinParent::MissingOwner => Error::Store("retained owner is missing".into()),
            }),
            Some(ProfileWalkFault::InvalidGraph) => {
                Some(Error::Store("invalid retained Profile graph".into()))
            }
        };
        let retained = project_profile_walk(&pins, &walk.discovered)
            .ok_or_else(|| Error::Store("invalid retained Profile graph".into()))?;
        let mut roots: BTreeSet<_> = retained.revisions.into_iter().map(str::to_owned).collect();
        if let Some(error) = fault {
            self.roots = roots;
            return Err(error);
        }
        let owners: BTreeMap<_, _> = retained
            .owners
            .into_iter()
            .map(|(id, subject)| (id.to_owned(), subject.to_owned()))
            .collect();
        roots.extend(owners.keys().cloned());
        self.roots.clear();
        Ok(Retained {
            pins: roots,
            owners,
        })
    }
    pub(in crate::store::account_erasure) fn contribution(
        &self,
        subject: &str,
    ) -> Result<usize, Error> {
        #[derive(serde::Serialize)]
        struct Portion<'a> {
            owners: BTreeMap<&'a String, &'a (String, u8)>,
            edges: BTreeMap<&'a String, &'a BTreeSet<String>>,
            roots: Vec<&'a String>,
        }
        let belongs = |pin: &str| {
            self.owners
                .get(pin.rsplit_once(':').map_or(pin, |(id, _)| id))
                .is_some_and(|(owner, _)| owner == subject)
        };
        super::super::progress::serialized_bytes(&Portion {
            owners: self
                .owners
                .iter()
                .filter(|(_, (owner, _))| owner == subject)
                .collect(),
            edges: self.edges.iter().filter(|(pin, _)| belongs(pin)).collect(),
            roots: self.roots.iter().filter(|pin| belongs(pin)).collect(),
        })
    }
}

// formal: core — Apply the checked Profile source, projection, budget, survivor and continuation decisions in order. | MongoDB and retained graph | Use the same BSON row and selected cohort member throughout the page. A short page advances only the checked source or member, and a full page keeps its actual final BSON key. | store::account_erasure::profile_discovery_rules::profile_page_cursor
pub(super) async fn page(
    db: &Database,
    subjects: &BTreeSet<String>,
    organizations: &BTreeSet<String>,
    state: &mut State,
) -> Result<Option<Retained>, Error> {
    let sources = profile_sources();
    let source = profile_page(state.source, state.owners.is_empty(), sources.len());
    let plan = profile_projection(source);
    let (name, owner_path, sandbox_path, projection) = match source {
        ProfilePage::Invalid => {
            return Err(Error::Store("invalid reference discovery source".into()))
        }
        ProfilePage::Finish => return state.finish().map(Some),
        ProfilePage::Owner(name, _) | ProfilePage::Draft(name) | ProfilePage::Revision(name) => {
            let mut projection = Document::new();
            for field in plan.fields.into_iter().flatten() {
                projection.insert(field, 1);
            }
            (name, plan.owner_field, None, projection)
        }
        ProfilePage::External(index) => {
            let (name, owner, fields) = &sources[index];
            let sandbox_path = profile_sandbox_scope(name);
            let mut projection = Document::new();
            for field in fields.iter().copied().chain(*owner).chain(sandbox_path) {
                projection.insert(field, 1);
            }
            (*name, *owner, sandbox_path, projection)
        }
    };

    let owner_scan = if let ProfilePage::Owner(_, kind) = source {
        let subject = subjects
            .iter()
            .nth(state.owner_index)
            .ok_or_else(|| Error::Store("invalid discovery member".into()))?;
        let owner_field = plan
            .owner_field
            .expect("owned Profile projection has an owner field");
        Some((subject, owner_field, kind))
    } else {
        None
    };
    let query = profile_query(
        plan,
        projection,
        owner_scan.map(|(subject, field, _)| (field, subject.as_str())),
        state.after.as_ref(),
    );
    let rows: Vec<Document> = majority_collection::<Document>(db, name)
        .find(query.filter)
        .projection(query.projection)
        .sort(query.sort)
        .hint(query.hint)
        .limit(query.limit)
        .await?
        .try_collect()
        .await?;

    for row in &rows {
        if let Some((subject, owner_field, kind)) = owner_scan {
            let id = profile_owned_row_id(row, plan.id_field, owner_field, subject)
                .ok_or_else(|| Error::InvalidRecord(name).attribute(subject))?;
            let count = state.owned_counts.entry(subject.clone()).or_default();
            match profile_charge(*count, ProfileBudget::Owned) {
                ProfileCharge::Continue(next) => *count = next,
                ProfileCharge::Exhausted {
                    class,
                    limit,
                    recorded,
                } => {
                    *count = recorded;
                    return Err(Error::capacity(subject, class, limit));
                }
            }
            state.owners.insert(id.into(), (subject.clone(), kind));
        } else if matches!(source, ProfilePage::Revision(_)) {
            let owned = graph::owned_revision(name, row, &state.owners)?
                .map(|(id, owner, rev)| (id.to_owned(), owner.to_owned(), rev));
            if let Some((id, subject, revision)) = owned {
                let mut children = BTreeSet::new();
                graph::collect(row.get("record"), &mut children);
                let count = state.links.entry(subject.clone()).or_default();
                match profile_charge(*count, ProfileBudget::Links(children.len())) {
                    ProfileCharge::Continue(next) => *count = next,
                    ProfileCharge::Exhausted {
                        class,
                        limit,
                        recorded,
                    } => {
                        *count = recorded;
                        return Err(Error::capacity(&subject, class, limit));
                    }
                }
                state.edges.insert(graph::key(&id, revision), children);
            } else {
                state.collect_roots(row.get("record"))?;
            }
        } else {
            let owner = owner_path
                .and_then(|path| super::super::context::value(row, path))
                .and_then(Bson::as_str);
            let sandbox = sandbox_path.and_then(|path| row.get_str(path).ok());
            if profile_external_roots(
                profile_member(subjects, owner),
                profile_member(organizations, row.get_str(plan.id_field).ok()),
                profile_member(organizations, sandbox),
            ) {
                state.collect_roots(Some(&Bson::Document(row.clone())))?;
            }
        }
    }

    let last = rows.last().and_then(|row| row.get(plan.id_field)).cloned();
    match profile_page_cursor(
        state.source,
        state.owner_index,
        subjects.len(),
        rows.len(),
        sources.len(),
        last,
    ) {
        ProfilePageCursor::Continue(last) => state.after = last,
        ProfilePageCursor::Advance {
            source,
            owner_index,
        } => {
            state.after = None;
            state.source = source;
            state.owner_index = owner_index;
        }
        ProfilePageCursor::Invalid => {
            return Err(Error::Store("invalid reference discovery source".into()))
        }
    }
    if matches!(
        profile_page(state.source, state.owners.is_empty(), sources.len()),
        ProfilePage::Finish
    ) {
        state.finish().map(Some)
    } else {
        Ok(None)
    }
}

struct ProfileQuery {
    filter: Document,
    projection: Document,
    sort: Document,
    hint: Hint,
    limit: i64,
}

// formal: core — Encode the checked Profile projection and pagination key. | BSON and MongoDB | Keep the original owner-index hint and forward the observed BSON key as a literal boundary. | store::account_erasure::profile_discovery_rules::profile_projection
fn profile_query(
    plan: ProfileProjection,
    mut projection: Document,
    owner: Option<(&str, &str)>,
    after: Option<&Bson>,
) -> ProfileQuery {
    let mut filter = Document::new();
    let hint = if let Some((field, subject)) = owner {
        filter.insert(field, subject);
        Hint::Keys(doc! {(field):1,(plan.id_field):1})
    } else {
        Hint::Name("_id_".into())
    };
    if let Some(after) = after {
        filter.insert(
            "$expr",
            doc! {"$gt":[format!("${}", plan.id_field),{"$literal":after}]},
        );
    }
    // _id remains implicitly projected and keeps MongoDB's original BSON ordering.
    projection.remove(plan.id_field);
    ProfileQuery {
        filter,
        projection,
        sort: doc! {(plan.id_field):1},
        hint,
        limit: plan.limit as i64,
    }
}

// formal: core — Read the stored Profile owner and identity from the checked projection. | BSON | Preserve an absent or nonstring field as absent before checking the selected subject's ownership. | store::account_erasure::profile_owner_rules::profile_owned_identity
fn profile_owned_row_id<'a>(
    row: &'a Document,
    id_field: &str,
    owner_field: &str,
    subject: &str,
) -> Option<&'a str> {
    profile_owned_identity(
        subject,
        row.get_str(owner_field).ok(),
        row.get_str(id_field).ok(),
    )
}

// formal: core — Look up the actual scalar observation in the supplied set for the Profile survivor rule. | BTreeSet | Forward both the stored scalar and the exact matched member. | store::account_erasure::profile_discovery_rules::profile_external_roots
pub(super) fn profile_member<'a>(
    set: &'a BTreeSet<String>,
    observed: Option<&'a str>,
) -> Option<(&'a str, &'a str)> {
    observed.and_then(|stored| set.get(stored).map(|member| (stored, member.as_str())))
}

#[cfg(test)]
#[test]
fn retained_profile_graph_follows_the_last_edge_through_a_cycle() {
    let mut state = State {
        owners: BTreeMap::from([
            ("sbp_root".into(), ("account-a".into(), 0)),
            ("sbp_first".into(), ("account-a".into(), 0)),
            ("sbp_last".into(), ("account-a".into(), 0)),
            ("wkp_leaf".into(), ("account-b".into(), 1)),
            ("agp_unused".into(), ("account-b".into(), 2)),
        ]),
        edges: BTreeMap::from([
            (
                "sbp_root:0000000001".into(),
                BTreeSet::from(["sbp_first:0000000001".into(), "sbp_last:0000000001".into()]),
            ),
            (
                "sbp_first:0000000001".into(),
                BTreeSet::from([
                    "agp_foreign:0000000001".into(),
                    "sbp_root:0000000001".into(),
                ]),
            ),
            (
                "sbp_last:0000000001".into(),
                BTreeSet::from(["wkp_leaf:0000000001".into()]),
            ),
            (
                "wkp_leaf:0000000001".into(),
                BTreeSet::from(["sbp_last:0000000001".into()]),
            ),
            ("agp_unused:0000000001".into(), BTreeSet::new()),
        ]),
        ..State::default()
    };
    let surviving = Bson::Document(doc! {"refs":[
        {"profile_id":"agp_foreign","revision":1_i32},
        {"profile_id":"sbp_root","revision":1_i32},
    ]});
    state.collect_roots(Some(&surviving)).unwrap();
    assert_eq!(state.roots, BTreeSet::from(["sbp_root:0000000001".into()]));

    let retained = state.finish().unwrap();
    assert_eq!(
        retained.pins,
        BTreeSet::from(
            [
                "sbp_root",
                "sbp_root:0000000001",
                "sbp_first",
                "sbp_first:0000000001",
                "sbp_last",
                "sbp_last:0000000001",
                "wkp_leaf",
                "wkp_leaf:0000000001",
            ]
            .map(str::to_owned)
        )
    );
    assert_eq!(
        retained.owners,
        BTreeMap::from([
            ("sbp_root".into(), "account-a".into()),
            ("sbp_first".into(), "account-a".into()),
            ("sbp_last".into(), "account-a".into()),
            ("wkp_leaf".into(), "account-b".into()),
        ])
    );
    assert!(state.roots.is_empty());
}

#[cfg(test)]
#[test]
fn retained_profile_graph_preserves_first_fault_and_pending_roots() {
    let root = "sbp_root:0000000001";
    let pending = "sbp_pending:0000000001";
    let missing = "wkp_missing:0000000001";
    let mut state = State {
        owners: BTreeMap::from([
            ("sbp_root".into(), ("account-a".into(), 0)),
            ("sbp_pending".into(), ("account-a".into(), 0)),
            ("wkp_missing".into(), ("account-b".into(), 1)),
            ("agp_unvisited".into(), ("account-a".into(), 2)),
        ]),
        edges: BTreeMap::from([
            (
                root.into(),
                BTreeSet::from([pending.into(), missing.into()]),
            ),
            (
                pending.into(),
                BTreeSet::from(["agp_unvisited:0000000001".into()]),
            ),
        ]),
        roots: BTreeSet::from([root.into()]),
        ..State::default()
    };
    let Err(Error::Blocked(block)) = state.finish() else {
        panic!("the last queued revision must fail first");
    };
    assert_eq!(
        block.reason,
        layer2_core::account_deletion::ErasureBlock::CorruptRecord {
            collection: "workspace_profile_revisions".into(),
        },
    );
    assert_eq!(
        block.subject_hash,
        layer2_core::document_artifacts::digest(b"account-b")
    );
    assert_eq!(
        state.roots,
        BTreeSet::from([root, pending, missing].map(str::to_owned))
    );
}

#[cfg(test)]
#[test]
fn profile_query_uses_the_owner_hint_and_the_actual_bson_page_key() {
    let cursor = Bson::ObjectId(mongodb::bson::oid::ObjectId::from_bytes([7; 12]));
    let sources = profile_sources();
    let names: Vec<_> = sources.iter().map(|source| source.0).collect();
    assert_eq!(
        names,
        [
            "sandboxes",
            "workspaces",
            "agents",
            "bots",
            "trigger_definitions",
            "trigger_definition_revisions",
            "event_worker_profiles",
            "event_worker_profile_revisions",
            "platform_settings",
        ]
    );
    assert_eq!(sources[7].2.last().copied(), Some("record.profiles.agent"));
    assert_eq!(sources[8].1, None);
    let page = profile_page(2, false, sources.len());
    assert_eq!(page, ProfilePage::Owner("agent_profiles", 2));
    let projection = profile_projection(page);
    let query = profile_query(
        projection,
        doc! {"owner":1,"_id":1},
        Some((projection.owner_field.unwrap(), "subject")),
        Some(&cursor),
    );
    assert_eq!(
        query.filter,
        doc! {
            "owner":"subject","$expr":{"$gt":["$_id",{"$literal":&cursor}]},
        }
    );
    assert_eq!(query.projection, doc! {"owner":1});
    assert_eq!(query.sort, doc! {"_id":1});
    assert!(matches!(query.hint, Hint::Keys(keys) if keys == doc! {"owner":1,"_id":1}));
    assert_eq!(query.limit, 500);
    assert_eq!(profile_page(17, false, 9), ProfilePage::External(8));
    assert_eq!(profile_page(18, false, 9), ProfilePage::Finish);
    assert_eq!(profile_page(18, false, 10), ProfilePage::External(9));
    assert_eq!(
        profile_page_cursor(2, 0, 2, 500, 9, Some(cursor.clone())),
        ProfilePageCursor::Continue(Some(cursor.clone())),
    );
    assert_eq!(
        profile_page_cursor(2, 0, 2, 499, 9, Some(cursor)),
        ProfilePageCursor::Advance {
            source: 2,
            owner_index: 1
        },
    );
}

#[cfg(test)]
#[test]
fn profile_survivors_keep_organization_roots_and_charge_the_full_link_count() {
    let deleting = Some(("owner", "owner"));
    assert!(!profile_external_roots(deleting, None, None));
    assert!(profile_external_roots(deleting, Some(("org", "org")), None));
    assert!(profile_external_roots(
        deleting,
        None,
        Some(("parent", "parent"))
    ));
    assert!(profile_external_roots(
        Some(("foreign", "owner")),
        None,
        None
    ));
    assert_eq!(
        profile_charge(19_999, ProfileBudget::Owned),
        ProfileCharge::Continue(20_000)
    );
    assert_eq!(
        profile_charge(99_998, ProfileBudget::Links(1)),
        ProfileCharge::Continue(100_000)
    );
    assert_eq!(
        profile_charge(99_998, ProfileBudget::Links(2)),
        ProfileCharge::Exhausted {
            class: "Profile revision links",
            limit: 100_000,
            recorded: 100_001
        },
    );
    assert_eq!(
        profile_charge(usize::MAX, ProfileBudget::Owned),
        ProfileCharge::Exhausted {
            class: "owned Profiles",
            limit: 20_000,
            recorded: usize::MAX
        },
    );
}

#[cfg(test)]
#[test]
fn owned_profile_requires_its_own_scalar_owner_and_identity() {
    let valid = doc! {"_id":"sbp_owned","owner":"subject"};
    let owner_array = doc! {"_id":"sbp_owned","owner":["subject"]};
    let wrong_owner = doc! {"_id":"sbp_owned","owner":"other"};
    let id_array = doc! {"_id":["sbp_owned"],"owner":"subject"};
    assert_eq!(
        profile_owned_row_id(&valid, "_id", "owner", "subject"),
        Some("sbp_owned")
    );
    assert_eq!(
        profile_owned_row_id(&owner_array, "_id", "owner", "subject"),
        None
    );
    assert_eq!(
        profile_owned_row_id(&wrong_owner, "_id", "owner", "subject"),
        None
    );
    assert_eq!(
        profile_owned_row_id(&id_array, "_id", "owner", "subject"),
        None
    );
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn owned_profile_array_candidate_holds_before_inventory_or_charge() {
    let db = super::super::tests::database().await;
    let profiles = majority_collection::<Document>(&db, "sandbox_profiles");
    profiles
        .create_index(
            mongodb::IndexModel::builder()
                .keys(doc! {"owner":1,"_id":1})
                .build(),
        )
        .await
        .unwrap();
    let damaged = doc! {"_id":"sbp_a","owner":["subject"]};
    profiles.insert_one(damaged.clone()).await.unwrap();
    profiles
        .insert_one(doc! {"_id":"sbp_b","owner":"subject"})
        .await
        .unwrap();
    profiles
        .insert_one(doc! {"_id":"sbp_c","owner":"foreign"})
        .await
        .unwrap();
    assert_eq!(
        profiles
            .count_documents(doc! {"owner":"subject"})
            .await
            .unwrap(),
        2
    );

    let subjects = ["subject".to_owned()].into();
    let organizations = BTreeSet::new();
    let mut state = State::default();
    let blocked = page(&db, &subjects, &organizations, &mut state).await;
    let Err(Error::Blocked(block)) = blocked else {
        panic!("array owner must refuse the owned Profile page");
    };
    assert_eq!(
        block.subject_hash,
        layer2_core::document_artifacts::digest(b"subject"),
    );
    assert_eq!(
        block.reason,
        layer2_core::account_deletion::ErasureBlock::CorruptRecord {
            collection: "sandbox_profiles".into(),
        },
    );
    assert!(state.owners.is_empty() && state.owned_counts.is_empty() && state.after.is_none());
    assert_eq!(
        profiles.find_one(doc! {"_id":"sbp_a"}).await.unwrap(),
        Some(damaged)
    );

    profiles
        .update_one(doc! {"_id":"sbp_a"}, doc! {"$set":{"owner":"subject"}})
        .await
        .unwrap();
    assert!(page(&db, &subjects, &organizations, &mut state)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        state.owners.keys().map(String::as_str).collect::<Vec<_>>(),
        ["sbp_a", "sbp_b"]
    );
    assert_eq!(state.owned_counts.get("subject"), Some(&2));
    db.drop().await.unwrap();
}
