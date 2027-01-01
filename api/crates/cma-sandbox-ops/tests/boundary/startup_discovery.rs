use cma_sandbox_ops::agent_worker::{
    startup_discovery::StartupDiscovery, startup_discovery_rules::*, startup_holds::Discovery,
};
use layer2_core::{
    agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope, PROTOCOL_VERSION},
    sandbox::{
        store::{
            AgentConnectionRecoveryCandidate, AgentWorkDiscovery, AgentWorkMutation,
            AgentWorkerStore, SandboxStoreError, StartupWorkFilter,
        },
        Agent, Page, PageRequest,
    },
    sandbox_shard_id, AgentId, SandboxId,
};
use std::{collections::BTreeSet, future::ready, sync::Mutex, time::SystemTime};

#[test]
fn qualified_discovery_rules_preserve_raw_edges() {
    use AgentDiscoveryLane::{Control, Skill, Startup};

    assert_eq!(startup_discovery_lane(0), (Control, 1, true));
    assert_eq!(startup_discovery_lane(1), (Startup, 2, true));
    assert_eq!(startup_discovery_lane(2), (Skill, 0, false));
    assert_eq!(startup_discovery_lane(3), (Control, 1, false));
    assert!(startup_discovery_scope(Some(("m", 4, 9)), ("m", 4, 9)));
    assert!(!startup_discovery_scope(Some(("m", 4, 9)), ("m", 4, 8)));
    assert!(!startup_discovery_scope(None, ("m", 4, 9)));
    assert!(startup_discovery_page(&[true, true], 2));
    assert!(!startup_discovery_page(&[true, true], 1));
    assert!(!startup_discovery_page(&[true, false, true], 3));
    assert!(startup_discovery_probe(&["s", "s"], "s"));
    assert!(!startup_discovery_probe(&["s", "other", "s"], "s"));
    assert!(startup_discovery_cursor(
        7,
        Some((b"time", b"a")),
        Some((7, b"time", b"b"))
    ));
    assert!(!startup_discovery_cursor(
        7,
        Some((b"time", b"b")),
        Some((7, b"time", b"b"))
    ));
    assert!(!startup_discovery_cursor(
        7,
        Some((b"time", b"b")),
        Some((6, b"time", b"c"))
    ));
    assert!(!startup_discovery_cursor(
        7,
        Some((b"later", b"a")),
        Some((7, b"earlier", b"z"))
    ));
    assert!(startup_discovery_cursor(
        7,
        Some((b"a", b"z")),
        Some((7, b"b", b"a"))
    ));
    assert_eq!(startup_discovery_remaining(4, 1), 3);
    assert_eq!(startup_discovery_remaining(4, 4), 0);
    assert!(!startup_discovery_limit(0, 200));
    assert!(startup_discovery_limit(200, 200));
    assert!(!startup_discovery_limit(201, 200));
    assert!(!startup_discovery_scope_present(&[]));
    assert!(startup_discovery_scope_present(&[0]));
    assert!(!startup_discovery_page_and_cursor(
        &[true, false],
        2,
        9,
        None,
        None
    ));
    assert!(startup_discovery_page_and_cursor(&[true], 1, 9, None, None));
    assert!(startup_discovery_ordinary_cursor(false));
    assert!(!startup_discovery_ordinary_cursor(true));
}

struct RecordingStore {
    calls: Mutex<Vec<(&'static str, u16, Option<String>)>>,
    sandbox: SandboxId,
}

#[async_trait::async_trait]
impl AgentWorkerStore for RecordingStore {
    async fn live_agent_connections(
        &self,
        _: &PageRequest,
    ) -> Result<Page<AgentConnectionRecoveryCandidate>, SandboxStoreError> {
        panic!("scoped startup does not discover live connections")
    }

    async fn due_agent_work_filtered(
        &self,
        _: &str,
        _: u16,
        _: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        panic!("scoped startup does not read unscoped work")
    }

    async fn claim_agent_work(
        &self,
        _: &AgentId,
        _: &str,
        _: String,
        _: String,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        panic!("discovery does not claim work")
    }

    async fn commit_agent_work(&self, _: AgentWorkMutation) -> Result<(), SandboxStoreError> {
        panic!("discovery does not publish work")
    }

    async fn due_in(
        &self,
        scope: &WorkScope<'_>,
        _: SystemTime,
        after: Option<&ScopedCursor<(String, AgentId)>>,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<DuePage<AgentId, (String, AgentId)>, SandboxStoreError> {
        let probe = matches!(filter.startup, StartupWorkFilter::Probe(_));
        self.calls.lock().unwrap().push((
            if probe { "probe" } else { "startup" },
            limit,
            after.map(|cursor| cursor.after.1.to_string()),
        ));
        let id = if probe {
            "probe"
        } else if after.is_some() {
            "ordinary-2"
        } else {
            "ordinary-1"
        };
        Ok(DuePage {
            candidates: vec![ScopedCandidate {
                id: AgentId(id.into()),
                sandbox_id: self.sandbox.clone(),
                shard_id: sandbox_shard_id(self.sandbox.as_str()),
                placement_revision: scope.placement_revision,
            }],
            next: Some(ScopedCursor {
                placement_revision: scope.placement_revision,
                after: ("2027-01-01T00:00:00Z".into(), AgentId(id.into())),
            }),
        })
    }

    async fn due_skills_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
        limit: u16,
        _: &BTreeSet<AgentId>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        self.calls.lock().unwrap().push(("skill", limit, None));
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn keeps_scope_cursor_and_lane_order() {
    let sandbox = SandboxId("scope-sandbox".into());
    let bucket = sandbox_shard_id(sandbox.as_str());
    let store = RecordingStore {
        calls: Mutex::new(Vec::new()),
        sandbox,
    };
    let mut scan = StartupDiscovery::default();
    let empty = BTreeSet::new();
    let buckets = [bucket];
    let member = |placement_revision| WorkScope {
        member_instance_id: "original",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision,
    };
    for (revision, result, continuation) in [
        (1, "ordinary-1", true),
        (1, "ordinary-2", false),
        (2, "ordinary-1", true),
    ] {
        let scope = member(revision);
        assert!(scan.enter(&scope));
        let signal = async {
            store.calls.lock().unwrap().push(("control", 5, None));
            Ok(Vec::new())
        };
        let (page, more) = scan
            .due_page_in(
                &store,
                &scope,
                SystemTime::UNIX_EPOCH,
                5,
                AgentWorkDiscovery::new(&empty, StartupWorkFilter::All),
                &empty,
                signal,
                ready(None),
            )
            .await
            .unwrap();
        assert_eq!(page[0].id.as_str(), result);
        assert_eq!(more, continuation);
    }
    assert_eq!(
        *store.calls.lock().unwrap(),
        [
            ("control", 5, None),
            ("startup", 5, None),
            ("skill", 5, None),
            ("control", 5, None),
            ("startup", 5, Some("ordinary-1".into())),
            ("control", 5, None),
            ("startup", 5, None),
        ]
    );
    let mut absent = member(2);
    absent.buckets = &[];
    assert!(!scan.enter(&absent));
}

#[tokio::test]
async fn keeps_probe_and_ordinary_cursor_distinct() {
    let sandbox = SandboxId("probe-sandbox".into());
    let buckets = [sandbox_shard_id(sandbox.as_str())];
    let store = RecordingStore {
        calls: Mutex::new(Vec::new()),
        sandbox: sandbox.clone(),
    };
    let mut scan = StartupDiscovery::default();
    let empty = BTreeSet::new();
    let scope = WorkScope {
        member_instance_id: "original",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 9,
    };
    assert!(scan.enter(&scope));
    for expected in ["ordinary-1", "ordinary-2"] {
        let (page, _) = scan
            .due_page_in(
                &store,
                &scope,
                SystemTime::UNIX_EPOCH,
                5,
                AgentWorkDiscovery::new(&empty, StartupWorkFilter::All),
                &empty,
                ready(Ok(Vec::new())),
                ready(Some(Discovery {
                    probe: Some(sandbox.clone()),
                    excluded: BTreeSet::new(),
                })),
            )
            .await
            .unwrap();
        assert_eq!(
            page.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["probe", expected]
        );
    }
    assert_eq!(
        *store.calls.lock().unwrap(),
        [
            ("probe", 1, None),
            ("startup", 4, None),
            ("skill", 5, None),
            ("probe", 1, None),
            ("startup", 4, Some("ordinary-1".into())),
        ]
    );
}
