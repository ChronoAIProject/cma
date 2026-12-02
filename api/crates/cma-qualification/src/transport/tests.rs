use super::*;
use layer2_core::qualification::{ControlCheckpoint, ControlSchedule, ScheduleEffect};
use serde_json::{json, Value};

const BUILD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "cmaq-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        ));
        let mut builder = fs::DirBuilder::new();
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700).create(&root).unwrap();
        Self(root)
    }

    fn socket(&self) -> PathBuf {
        self.0.join("c.sock")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn plan() -> Value {
    json!({
        "version": 1, "build": BUILD, "request_digest": vec![1; 32],
        "agent_digest": vec![2; 32], "lifetime_ms": 5000
    })
}

#[test]
fn revoke_plan_requires_two_distinct_predeclared_agents() {
    let mut value = plan();
    value["mode"] = json!("receiver_revoke");
    let parse = |value: &Value| Plan::parse(&serde_json::to_vec(value).unwrap(), BUILD);
    assert!(parse(&value).is_err());
    value["invalid_agent_digest"] = json!(vec![2; 32]);
    assert!(parse(&value).is_err());
    value["invalid_agent_digest"] = json!(vec![3; 32]);
    assert!(parse(&value).is_ok());
    value["mode"] = json!("renewal");
    assert!(parse(&value).is_err());
}

#[test]
fn plans_reject_unknown_fields_duplicate_fields_wrong_build_and_public_permissions() {
    let fixture = Fixture::new();
    let path = fixture.0.join("plan.json");
    let bytes = serde_json::to_vec(&plan()).unwrap();
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    use std::io::Write;
    file.write_all(&bytes).unwrap();
    assert!(Plan::open(&path, BUILD).is_ok());
    assert!(Plan::open(&path, "different-build").is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(Plan::open(&path, BUILD).is_err());
    let mut unknown = plan();
    unknown["actor"] = json!("unselected");
    assert!(Plan::parse(&serde_json::to_vec(&unknown).unwrap(), BUILD).is_err());
    let mut ambiguous = bytes;
    ambiguous.splice(1..1, b"\"version\":1,".iter().copied());
    assert!(Plan::parse(&ambiguous, BUILD).is_err());
}

async fn request(peer: &mut UnixStream, digest: [u8; 32], sequence: u8, action: &str) -> Value {
    exchange(
        peer,
        json!({
            "plan_digest": digest, "sequence": sequence, "action": action
        }),
    )
    .await
}

async fn exchange(peer: &mut UnixStream, request: Value) -> Value {
    let bytes = serde_json::to_vec(&request).unwrap();
    peer.write_u32(bytes.len() as u32).await.unwrap();
    peer.write_all(&bytes).await.unwrap();
    let length = peer.read_u32().await.unwrap() as usize;
    let mut reply = vec![0; length];
    peer.read_exact(&mut reply).await.unwrap();
    serde_json::from_slice(&reply).unwrap()
}

#[tokio::test]
async fn typed_control_socket_preserves_the_build_plan_and_original_schedule() {
    let fixture = Fixture::new();
    let mut document = plan();
    document["observation"] = json!("delete");
    let bytes = serde_json::to_vec(&document).unwrap();
    let plan = Plan::parse(&bytes, BUILD).unwrap();
    assert!(Plan::parse(&bytes, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").is_err());
    let (context, digest) = (plan.context, plan.digest);
    let registry = Registry::default();
    let _server =
        ControlServer::bind(fixture.socket(), plan, registry.clone(), None, None).unwrap();
    let mut peer = UnixStream::connect(fixture.socket()).await.unwrap();
    assert_eq!(
        request(&mut peer, digest, 0, "arm").await["status"],
        "armed"
    );
    let actual = ControlSchedule {
        agent_revision: 14,
        effect: ScheduleEffect::Existing,
    };
    registry
        .after_durable_schedule(ControlOperation::Stop, context, actual, None)
        .await;
    assert_eq!(
        request(&mut peer, digest, 1, "observe").await["status"],
        "observation_unavailable"
    );
    let handler = tokio::spawn(async move {
        registry
            .after_durable_schedule(ControlOperation::Delete, context, actual, None)
            .await;
    });
    assert_eq!(
        request(&mut peer, digest, 2, "wait").await,
        json!({"status":"reached","agent_revision":14,"scheduled":false})
    );
    let observed = request(&mut peer, digest, 3, "observe").await;
    assert_eq!(observed["status"], "observation");
    assert_eq!(observed["observation"]["candidate_sha"], BUILD);
    assert_eq!(
        observed["observation"]["plan_digest"],
        json!(Digest(digest))
    );
    assert_eq!(
        observed["observation"]["request_digest"],
        json!(Digest(context.digest()))
    );
    assert_eq!(
        observed["observation"]["resource_digest"],
        json!(Digest(context.agent_digest()))
    );
    assert_eq!(observed["observation"]["observation"]["agent_revision"], 14);
    assert_eq!(observed["observation"]["observation"]["scheduled"], false);
    assert_eq!(request(&mut peer, digest, 3, "observe").await, observed);
    assert!(!handler.is_finished());
    drop(peer);
    timeout(IO_TIMEOUT, handler).await.unwrap().unwrap();
}

async fn ownership_fixture(
    store: &layer2_core::agent_ownership::test_support::MemoryOwnershipStore,
    policy: layer2_core::agent_ownership::MaintenancePolicy,
) -> (
    Arc<OwnershipCoordinator>,
    Arc<layer2_core::agent_ownership::Authority>,
) {
    use layer2_core::{
        agent_ownership::{Member, PROTOCOL_VERSION},
        AgentId,
    };
    let coordinator = OwnershipCoordinator::register_with_policy(
        store.client(),
        Member {
            instance_id: "fixture-instance".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://127.0.0.1:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 2,
        },
        false,
        policy,
    )
    .await
    .unwrap();
    let authority = coordinator
        .acquire(&AgentId("selected".into()))
        .await
        .unwrap()
        .unwrap();
    (coordinator, authority)
}

async fn owner_plan(
    mode: &str,
    coordinator: &OwnershipCoordinator,
    token: &layer2_core::agent_ownership::OwnershipToken,
) -> (Plan, [u8; 32]) {
    use layer2_core::agent_ownership::qualification_owner_digest;
    let mut document = plan();
    let capture = coordinator
        .capture_qualification_owner(token)
        .await
        .unwrap();
    let owner_digest = qualification_owner_digest(token);
    document["agent_digest"] = json!(capture.agent_digest());
    document["owner_digest"] = json!(owner_digest);
    document["observation"] = json!(mode);
    document["mode"] = json!(mode);
    (
        Plan::parse(&serde_json::to_vec(&document).unwrap(), BUILD).unwrap(),
        owner_digest,
    )
}

async fn arm_owner(peer: &mut UnixStream, digest: [u8; 32], owner: [u8; 32]) {
    for (sequence, selection, expected) in [(0, [0; 32], "refused"), (1, owner, "armed")] {
        let reply = exchange(
            peer,
            json!({
                "plan_digest": digest, "sequence": sequence, "action": "arm",
                "owner_digest": selection,
            }),
        )
        .await;
        assert_eq!(reply["status"], expected);
    }
}

#[tokio::test]
async fn typed_renewal_socket_reports_the_exact_store_outcome_and_owner() {
    use layer2_core::agent_ownership::{test_support::MemoryOwnershipStore, MaintenancePolicy};
    for unavailable in [false, true] {
        let fixture = Fixture::new();
        let store = MemoryOwnershipStore::default();
        let (coordinator, authority) = ownership_fixture(&store, MaintenancePolicy::Legacy).await;
        let (plan, owner) = owner_plan("renewal", &coordinator, &authority.token).await;
        let digest = plan.digest;
        let isolated = store.client();
        isolated.partition(unavailable);
        let registry = Registry::default();
        assert!(coordinator.attach_qualification_renewal(Arc::new(registry.clone())));
        let _server = ControlServer::bind(
            fixture.socket(),
            plan,
            registry,
            Some(coordinator.clone()),
            Some(isolated),
        )
        .unwrap();
        let mut peer = UnixStream::connect(fixture.socket()).await.unwrap();
        arm_owner(&mut peer, digest, owner).await;
        let pending = request(&mut peer, digest, 2, "wait").await;
        assert_eq!(pending["status"], "renewal");
        assert_eq!(pending["started"], false);
        assert!(pending["result"].is_null());
        tokio::time::sleep(Duration::from_millis(10)).await;
        let worker = tokio::spawn(async move { coordinator.maintain().await });
        let reply = timeout(IO_TIMEOUT, request(&mut peer, digest, 3, "observe"))
            .await
            .unwrap();
        assert_eq!(reply["status"], "observation");
        assert_eq!(request(&mut peer, digest, 3, "observe").await, reply);
        let observation = &reply["observation"];
        assert_eq!(
            observation["authority"]["owner_digest"],
            json!(Digest(owner))
        );
        assert_eq!(observation["authority"]["epoch"], authority.token.epoch);
        let result = &observation["observation"]["result"];
        if unavailable {
            assert_eq!(result["refused"]["reason"], "unavailable");
        } else {
            let lease = store
                .owner(&authority.token.agent_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(result["committed"]["expires_at_ms"], lease.expires_at_ms);
        }
        drop(peer);
        // A committed renewal withholds its reply from the caller, so the
        // coordinator returns only after its own store deadline expires.
        let caller_deadline =
            Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS);
        timeout(caller_deadline + IO_TIMEOUT, worker)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}

#[tokio::test]
async fn typed_handoff_socket_selects_only_the_fenced_owner_outcome() {
    use layer2_core::agent_ownership::{
        test_support::MemoryOwnershipStore, MaintenancePolicy, OwnershipError, Settlement,
    };
    let fixture = Fixture::new();
    let store = MemoryOwnershipStore::default();
    let (coordinator, authority) =
        ownership_fixture(&store, MaintenancePolicy::ContainFailures).await;
    let (plan, owner) = owner_plan("handoff", &coordinator, &authority.token).await;
    let (context, digest) = (plan.context, plan.digest);
    let registry = Registry::default();
    let _server = ControlServer::bind(
        fixture.socket(),
        plan,
        registry.clone(),
        Some(coordinator.clone()),
        None,
    )
    .unwrap();
    let mut peer = UnixStream::connect(fixture.socket()).await.unwrap();
    arm_owner(&mut peer, digest, owner).await;
    let mut other = authority.token.clone();
    other.epoch += 1;
    registry.observe_handoff(context, &other, &Err(OwnershipError::Stale));
    let settlement = coordinator
        .retirement_background(&authority)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settlement, Settlement::Released);
    assert_eq!(store.owner(&authority.token.agent_id).await.unwrap(), None);
    registry.observe_handoff(context, &authority.token, &Ok(settlement));
    let observed = request(&mut peer, digest, 2, "wait").await;
    assert_eq!(observed["status"], "observation");
    assert_eq!(
        observed["observation"]["authority"]["owner_digest"],
        json!(Digest(owner))
    );
    assert_eq!(
        observed["observation"]["observation"]["result"],
        json!("released")
    );
    assert_eq!(request(&mut peer, digest, 2, "wait").await, observed);
}

#[tokio::test]
async fn local_socket_replays_exact_commands_and_disconnect_releases_the_handler() {
    let fixture = Fixture::new();
    let plan = Plan::parse(&serde_json::to_vec(&plan()).unwrap(), BUILD).unwrap();
    let digest = plan.digest;
    let context = plan.context;
    let registry = Registry::default();
    let server = ControlServer::bind(fixture.socket(), plan, registry.clone(), None, None).unwrap();
    assert_eq!(
        fs::symlink_metadata(fixture.socket()).unwrap().mode() & 0o777,
        0o600
    );
    let mut peer = UnixStream::connect(fixture.socket()).await.unwrap();
    assert_eq!(
        request(&mut peer, digest, 0, "arm").await["status"],
        "armed"
    );
    let handler = tokio::spawn(async move {
        registry
            .after_schedule(
                context,
                ControlSchedule {
                    agent_revision: 4,
                    effect: ScheduleEffect::Scheduled,
                },
            )
            .await;
    });
    let reached = request(&mut peer, digest, 1, "wait").await;
    assert_eq!(
        reached,
        json!({"status":"reached","agent_revision":4,"scheduled":true})
    );
    assert_eq!(request(&mut peer, digest, 1, "wait").await, reached);
    assert_eq!(
        request(&mut peer, digest, 0, "arm").await["status"],
        "armed"
    );
    assert!(!handler.is_finished());
    drop(peer);
    timeout(IO_TIMEOUT, handler).await.unwrap().unwrap();
    let mut reconnected = UnixStream::connect(fixture.socket()).await.unwrap();
    assert_eq!(
        request(&mut reconnected, digest, 0, "arm").await["status"],
        "refused"
    );
    drop(server);
    assert!(!fixture.socket().exists());
}

#[tokio::test]
async fn command_frames_refuse_oversized_and_ambiguous_input() {
    let digest = serde_json::to_string(&[1_u8; 32].as_slice()).unwrap();
    let ambiguous =
        format!(r#"{{"plan_digest":{digest},"sequence":0,"action":"arm","action":"release"}}"#);
    let (mut sender, mut reader) = UnixStream::pair().unwrap();
    sender.write_u32((MAX_FRAME + 1) as u32).await.unwrap();
    assert_eq!(
        read_request(&mut reader).await.unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    sender.write_u32(ambiguous.len() as u32).await.unwrap();
    sender.write_all(ambiguous.as_bytes()).await.unwrap();
    assert_eq!(
        read_request(&mut reader).await.unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

#[tokio::test]
async fn changed_replay_closes_the_connection_and_releases_the_checkpoint() {
    let fixture = Fixture::new();
    let plan = Plan::parse(&serde_json::to_vec(&plan()).unwrap(), BUILD).unwrap();
    let digest = plan.digest;
    let context = plan.context;
    let registry = Registry::default();
    let _server =
        ControlServer::bind(fixture.socket(), plan, registry.clone(), None, None).unwrap();
    let mut peer = UnixStream::connect(fixture.socket()).await.unwrap();
    assert_eq!(
        request(&mut peer, digest, 0, "arm").await["status"],
        "armed"
    );
    let handler = tokio::spawn(async move {
        registry
            .after_schedule(
                context,
                ControlSchedule {
                    agent_revision: 4,
                    effect: ScheduleEffect::Scheduled,
                },
            )
            .await;
    });
    assert_eq!(
        request(&mut peer, digest, 1, "wait").await["status"],
        "reached"
    );
    let changed = serde_json::to_vec(&json!({
        "plan_digest": digest, "sequence": 1, "action": "release"
    }))
    .unwrap();
    peer.write_u32(changed.len() as u32).await.unwrap();
    peer.write_all(&changed).await.unwrap();
    assert_eq!(
        timeout(IO_TIMEOUT, peer.read_u8())
            .await
            .unwrap()
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
    timeout(IO_TIMEOUT, handler).await.unwrap().unwrap();
}
