use cma_qualification::{
    startup::startup_options,
    transport::{ControlServer, Plan},
    Registry,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};

const BUILD: &str = "0123456789abcdef0123456789abcdef01234567";

struct PlanFile(PathBuf);

impl PlanFile {
    fn new() -> Self {
        let directory = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "cmaq-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .unwrap();
        let path = directory.join("plan");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        Self(path)
    }

    fn load(&self, document: &serde_json::Value) -> Result<Plan, String> {
        self.load_as(document, BUILD)
    }

    fn load_as(&self, document: &serde_json::Value, build: &str) -> Result<Plan, String> {
        let mut file = fs::File::create(&self.0).unwrap();
        file.write_all(&serde_json::to_vec(document).unwrap())
            .unwrap();
        Plan::open(&self.0, build).map_err(|error| error.to_string())
    }
}

impl Drop for PlanFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_dir(self.0.parent().unwrap());
    }
}

#[test]
fn revoke_selector_boundaries() {
    let file = PlanFile::new();
    let mut document = json!({
        "version": 1, "build": BUILD, "request_digest": vec![1; 32],
        "agent_digest": vec![2; 32], "lifetime_ms": 30000,
        "mode": "receiver_revoke", "invalid_agent_digest": vec![2; 32]
    });
    let message = "qualification revoke Agent selectors refused";
    assert_eq!(file.load(&document).err().as_deref(), Some(message));
    document["invalid_agent_digest"][31] = json!(3);
    assert!(file.load(&document).is_ok());
    document["mode"] = json!("control");
    assert_eq!(file.load(&document).err().as_deref(), Some(message));
    document["invalid_agent_digest"] = json!(null);
    assert!(file.load(&document).is_ok());
    document["mode"] = json!("receiver_revoke");
    assert_eq!(file.load(&document).err().as_deref(), Some(message));
}

#[test]
fn build_and_plan_limits() {
    let file = PlanFile::new();
    let mut document = json!({
        "version": 1, "build": BUILD, "request_digest": vec![1; 32],
        "agent_digest": vec![2; 32], "lifetime_ms": 30000
    });
    let build_refusal = "qualification plan build identity refused";
    let mut exact = serde_json::to_vec(&document).unwrap();
    exact.resize(2048, b' ');
    fs::write(&file.0, &exact).unwrap();
    assert!(Plan::open(&file.0, BUILD).is_ok());
    exact.push(b' ');
    fs::write(&file.0, &exact).unwrap();
    assert_eq!(
        Plan::open(&file.0, BUILD).err().unwrap().to_string(),
        "qualification plan exceeds its bound"
    );
    assert!(file.load(&document).is_ok());
    let other = "0123456789abcdef0123456789abcdef01234568";
    assert_eq!(
        file.load_as(&document, other).err().as_deref(),
        Some(build_refusal)
    );
    let uppercase = BUILD.to_uppercase();
    document["build"] = json!(uppercase);
    assert_eq!(
        file.load_as(&document, &uppercase).err().as_deref(),
        Some(build_refusal)
    );
    document["build"] = json!(BUILD);
    document["version"] = json!(2);
    document["lifetime_ms"] = json!(30001);
    assert_eq!(file.load(&document).err().as_deref(), Some(build_refusal));
    document["version"] = json!(1);
    assert_eq!(
        file.load(&document).err().as_deref(),
        Some("qualification plan lifetime refused")
    );
}

fn document() -> serde_json::Value {
    json!({
        "version": 1, "build": BUILD, "request_digest": vec![1; 32],
        "agent_digest": vec![2; 32], "lifetime_ms": 30000
    })
}

#[test]
fn observation_selectors() {
    let file = PlanFile::new();
    for (mode, observation, owner, accepted) in [
        ("control", Some("stop"), false, true),
        ("control", Some("delete"), true, false),
        ("control_with_owner", Some("delete"), true, true),
        ("control_with_owner", Some("stop"), false, false),
        ("renewal", None, false, true),
        ("renewal", Some("renewal"), true, true),
        ("renewal", Some("renewal"), false, false),
        ("handoff", None, false, false),
        ("handoff", Some("handoff"), true, true),
        ("handoff", Some("renewal"), true, false),
    ] {
        let mut plan = document();
        plan["mode"] = json!(mode);
        plan["observation"] = json!(observation);
        if owner {
            plan["owner_digest"] = json!(vec![9; 32]);
        }
        let result = file.load(&plan);
        if accepted {
            assert_eq!(result.unwrap().needs_renewal_store(), mode == "renewal");
        } else {
            assert_eq!(
                result.err().as_deref(),
                Some("qualification observation selector refused")
            );
        }
    }
}

#[tokio::test]
async fn binding_refusal_order() {
    let file = PlanFile::new();
    let socket = file.0.with_file_name("c.sock");
    let mut document = document();
    document["mode"] = json!("renewal");
    let plan = file.load(&document).unwrap();
    let result = ControlServer::bind(socket.clone(), plan, Registry::default(), None, None);
    assert_eq!(
        result.err().unwrap().to_string(),
        "qualification owner selector has no coordinator"
    );
    assert!(!socket.exists());
    document["mode"] = json!("control");
    let plan = file.load(&document).unwrap();
    let store = layer2_core::agent_ownership::test_support::MemoryOwnershipStore::default();
    let result = ControlServer::bind(
        socket.clone(),
        plan,
        Registry::default(),
        None,
        Some(store.client()),
    );
    assert_eq!(
        result.err().unwrap().to_string(),
        "qualification isolated renewal store refused"
    );
    assert!(!socket.exists());
}

#[tokio::test]
async fn startup_is_explicit_and_renewal_is_lazy() {
    let file = PlanFile::new();
    let socket = file.0.with_file_name("c.sock");
    let flags = [
        "--qualification-plan".to_owned(),
        file.0.to_str().unwrap().to_owned(),
        "--qualification-control-socket".to_owned(),
        socket.to_str().unwrap().to_owned(),
    ];
    let usage = "usage: cma --qualification-plan PLAN --qualification-control-socket SOCKET";
    assert!(startup_options(&["--other".to_owned()], None).is_none());
    assert_eq!(
        startup_options(&flags[..3], None).unwrap().err(),
        Some(usage)
    );
    assert_eq!(
        startup_options(&flags, None).unwrap().err(),
        Some("qualification build identity missing")
    );
    let mut relative = flags.clone();
    relative[1] = "relative".into();
    assert_eq!(
        startup_options(&relative, Some(BUILD)).unwrap().err(),
        Some(usage)
    );
    let mut swapped = flags.clone();
    swapped.rotate_left(2);
    file.load(&document()).unwrap();
    let options = startup_options(&swapped, Some(BUILD)).unwrap().unwrap();
    let server = options
        .bind(Registry::default(), None, || async {
            panic!("a control plan must not open a renewal store")
        })
        .await
        .unwrap();
    assert!(socket.exists());
    server.stop().await.unwrap();
    assert!(!socket.exists());
    let mut renewal = document();
    renewal["mode"] = json!("renewal");
    file.load(&renewal).unwrap();
    let options = startup_options(&flags, Some(BUILD)).unwrap().unwrap();
    let result = options
        .bind(Registry::default(), None, || async {
            panic!("a missing coordinator must be refused first")
        })
        .await;
    assert_eq!(
        result.err().as_deref(),
        Some("qualification renewal requires Agent ownership")
    );
}

async fn exchange(peer: &mut UnixStream, command: &serde_json::Value) -> Option<serde_json::Value> {
    let bytes = serde_json::to_vec(command).unwrap();
    peer.write_u32(bytes.len() as u32).await.unwrap();
    peer.write_all(&bytes).await.unwrap();
    let length = peer.read_u32().await.ok()?;
    let mut reply = vec![0; length as usize];
    peer.read_exact(&mut reply).await.unwrap();
    Some(serde_json::from_slice(&reply).unwrap())
}

#[tokio::test]
async fn command_replay_and_sequence() {
    let file = PlanFile::new();
    let socket = file.0.with_file_name("c.sock");
    let plan = file.load(&document()).unwrap();
    let digest: [u8; 32] = Sha256::digest(fs::read(&file.0).unwrap()).into();
    let server =
        ControlServer::bind(socket.clone(), plan, Registry::default(), None, None).unwrap();
    let command =
        |sequence, action| json!({"sequence": sequence, "action": action, "plan_digest": digest});
    let mut peer = UnixStream::connect(&socket).await.unwrap();
    for sequence in 0..8 {
        let request = command(sequence, "release");
        assert_eq!(
            exchange(&mut peer, &request).await,
            Some(json!({"status":"refused"}))
        );
    }
    assert_eq!(
        exchange(&mut peer, &command(0, "release")).await,
        Some(json!({"status":"refused"}))
    );
    assert_eq!(exchange(&mut peer, &command(8, "release")).await, None);
    drop(peer);

    for change in [
        command(0, "wait"),
        command(2, "release"),
        command(1, "inspect_revoke"),
    ] {
        let mut peer = UnixStream::connect(&socket).await.unwrap();
        assert_eq!(
            exchange(&mut peer, &command(0, "release")).await,
            Some(json!({"status":"refused"}))
        );
        assert_eq!(exchange(&mut peer, &change).await, None);
    }
    let mut peer = UnixStream::connect(&socket).await.unwrap();
    let mut arm = command(0, "arm");
    arm["owner_digest"] = json!(vec![2; 32]);
    assert_eq!(
        exchange(&mut peer, &arm).await,
        Some(json!({"status":"refused"}))
    );
    arm["owner_digest"][31] = json!(1);
    assert_eq!(exchange(&mut peer, &arm).await, None);
    drop(peer);
    for length in [0, 2049] {
        let mut peer = UnixStream::connect(&socket).await.unwrap();
        peer.write_u32(length).await.unwrap();
        assert_eq!(
            peer.read_u8().await.unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof
        );
    }
    server.stop().await.unwrap();
}
