use cma_sandbox_ops::credential_delivery::{run, CredentialDeliveryPort};
use cma_sandbox_ops::credential_delivery_rules::{
    credential_delivery_count, credential_delivery_page_full, remember_credential_delivery_error,
    CredentialDeliveryError,
};
use layer2_core::agent_ownership::{ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer2_core::SandboxId;
use std::sync::Mutex;

struct RecordingPort {
    rows: &'static [&'static str],
    events: Mutex<Vec<String>>,
}

impl RecordingPort {
    fn new(rows: &'static [&'static str]) -> Self {
        Self {
            rows,
            events: Mutex::default(),
        }
    }

    fn record(&self, action: &str, id: &str) {
        self.events.lock().unwrap().push(format!("{action}:{id}"));
    }
}

fn id(name: &str) -> SandboxId {
    SandboxId(name.into())
}

fn scope() -> WorkScope<'static> {
    WorkScope {
        member_instance_id: "member-4",
        protocol: 1,
        buckets: &[11],
        placement_revision: 17,
    }
}

#[async_trait::async_trait]
impl CredentialDeliveryPort for RecordingPort {
    type Proof = (SandboxId, u64);
    type Reservation<'a> = &'a SandboxId;

    async fn due(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&SandboxId>,
        limit: u16,
    ) -> Result<Vec<(Sandbox, u64)>, SandboxStoreError> {
        assert_eq!(scope.placement_revision, 17);
        assert_eq!(usize::from(limit), self.rows.len());
        self.record("due", after.map_or("start", SandboxId::as_str));
        if after.is_some() {
            return Ok(Vec::new());
        }
        Ok(self
            .rows
            .iter()
            .map(|name| {
                let (mut sandbox, _) = super::runtime_authority_fixture();
                sandbox.id = id(name);
                (sandbox, 42)
            })
            .collect())
    }

    fn placement_accepts(&self, candidate: &ScopedCandidate<SandboxId>) -> bool {
        assert_eq!(candidate.id, candidate.sandbox_id);
        assert_eq!(candidate.placement_revision, 17);
        let sandbox = candidate.id.as_str();
        let mut events = self.events.lock().unwrap();
        let moved = sandbox == "moved" && events.iter().any(|event| event == "confirm:moved");
        events.push(format!("placement:{sandbox}"));
        sandbox != "stop-page" && !moved
    }

    fn reserve<'a>(&'a self, sandbox: &'a SandboxId) -> Option<Self::Reservation<'a>> {
        self.record("reserve", sandbox.as_str());
        (sandbox.as_str() != "busy").then_some(sandbox)
    }

    async fn confirm(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        epoch: u64,
    ) -> Result<Option<Self::Proof>, SandboxStoreError> {
        assert_eq!(scope.member_instance_id, "member-4");
        assert_eq!(epoch, 42);
        self.record("confirm", sandbox.id.as_str());
        match sandbox.id.as_str() {
            "unconfirmed" => Ok(None),
            "conflict" => Err(SandboxStoreError::Conflict),
            "first-error" => Err(SandboxStoreError::NotFound),
            _ => Ok(Some((sandbox.id.clone(), epoch))),
        }
    }

    async fn maintain(
        &self,
        candidate: &ScopedCandidate<SandboxId>,
        sandbox: &Sandbox,
        proof: Self::Proof,
        member: &str,
    ) -> Result<bool, SandboxStoreError> {
        assert_eq!(candidate.id, sandbox.id);
        assert_eq!(proof, (sandbox.id.clone(), 42));
        assert_eq!(member, "member-4");
        self.record("maintain", sandbox.id.as_str());
        match sandbox.id.as_str() {
            "idle" => Ok(false),
            "later-error" => Err(SandboxStoreError::Unavailable("later error".into())),
            _ => Ok(true),
        }
    }
}

#[tokio::test]
async fn credential_maintenance_requires_confirmation_and_a_second_placement_check() {
    let port = RecordingPort::new(&[
        "busy",
        "unconfirmed",
        "conflict",
        "moved",
        "delivered",
        "idle",
        "stop-page",
        "after-stop",
    ]);
    let cursor = tokio::sync::Mutex::new(Some(ScopedCursor {
        placement_revision: 16,
        after: id("stale"),
    }));
    fn assert_send(_: impl Send) {}
    assert_send(run(&port, &cursor, &scope(), 8));
    assert_eq!(run(&port, &cursor, &scope(), 8).await, Ok(1));
    assert_eq!(run(&port, &cursor, &scope(), 8).await, Ok(0));
    assert!(cursor.lock().await.is_none());
    assert_eq!(
        *port.events.lock().unwrap(),
        [
            "due:start",
            "placement:busy",
            "reserve:busy",
            "placement:unconfirmed",
            "reserve:unconfirmed",
            "confirm:unconfirmed",
            "placement:conflict",
            "reserve:conflict",
            "confirm:conflict",
            "placement:moved",
            "reserve:moved",
            "confirm:moved",
            "placement:moved",
            "placement:delivered",
            "reserve:delivered",
            "confirm:delivered",
            "placement:delivered",
            "maintain:delivered",
            "placement:idle",
            "reserve:idle",
            "confirm:idle",
            "placement:idle",
            "maintain:idle",
            "placement:stop-page",
            "due:after-stop",
        ]
    );
}

#[tokio::test]
async fn credential_maintenance_returns_the_first_nonconflict_error() {
    let port = RecordingPort::new(&["conflict", "first-error", "later-error", "delivered"]);
    let cursor = tokio::sync::Mutex::new(None);
    assert_eq!(
        run(&port, &cursor, &scope(), 4).await,
        Err(SandboxStoreError::NotFound)
    );
    let events = port.events.lock().unwrap();
    assert_eq!(
        *events,
        [
            "due:start",
            "placement:conflict",
            "reserve:conflict",
            "confirm:conflict",
            "placement:first-error",
            "reserve:first-error",
            "confirm:first-error",
            "placement:later-error",
            "reserve:later-error",
            "confirm:later-error",
            "placement:later-error",
            "maintain:later-error",
            "placement:delivered",
            "reserve:delivered",
            "confirm:delivered",
            "placement:delivered",
            "maintain:delivered",
        ]
    );
}

#[test]
fn credential_delivery_page_full_rule() {
    assert!(credential_delivery_page_full(50, 50));
    assert!(!credential_delivery_page_full(51, 50));
    assert!(!credential_delivery_page_full(49, 50));
    assert!(!credential_delivery_page_full(0, 0));
}

#[test]
fn credential_delivery_count_rule() {
    assert_eq!(credential_delivery_count(true), 1);
    assert_eq!(credential_delivery_count(false), 0);
}

#[test]
fn remember_credential_delivery_error_rule() {
    assert!(remember_credential_delivery_error(
        CredentialDeliveryError::Other,
        false
    ));
    assert!(!remember_credential_delivery_error(
        CredentialDeliveryError::Other,
        true
    ));
    assert!(!remember_credential_delivery_error(
        CredentialDeliveryError::Conflict,
        false
    ));
}
