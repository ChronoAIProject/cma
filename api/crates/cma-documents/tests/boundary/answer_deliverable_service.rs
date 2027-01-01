use super::agent_artifact_service_boundary::{owner, ArtifactFixture, ArtifactFixtureError};
use cma_documents::{
    answer_deliverables::{
        AnswerDeliverableReading, AnswerDeliverableService, DeliverableAccess,
        DeliverableAnswerReads, DeliverableError, DeliverableFiles, DeliverablePorts,
        DeliverableReference, DeliverableResource, DeliverableRuntimeAuth,
        DeliverableRuntimeLineage, DeliverableRuntimeRefusal, DeliverableRuntimeRequester,
        DeliverableStatus, DeliverableTask, DeliverableTaskAgent, DeliverableTaskSave,
        DeliverableTaskStore,
    },
    deliverable_runtime_authority::{DeliverableRuntimeBinding, DeliverableRuntimeIdentity},
    deliverable_status::ObservedDeliverableFailure,
};
use cma_types::{ids::AgentCommandId, resource_access::ResourceActor, AgentId, Caller, SubjectId};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};

const DIGEST: &str = "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881";
const PATH: &str = "cma/worktree/result.txt";
const TURN: u64 = 3;

type Context = (Caller, ResourceActor);

struct Ports;

impl DeliverablePorts for Ports {
    type Artifacts = ArtifactFixture;
    type Reads = Reads;
    type Files = Files;
    type Tasks = Tasks;

    fn file_failure(error: &FileFailure) -> ObservedDeliverableFailure {
        match error {
            FileFailure::Missing => ObservedDeliverableFailure::FileMissing,
            FileFailure::Invalid => ObservedDeliverableFailure::Other,
        }
    }

    fn sandbox_home() -> &'static str {
        "/home/cma"
    }
    fn invalid_file_path() -> FileFailure {
        FileFailure::Invalid
    }
    fn artifact_refused(_: &ArtifactFixtureError) -> bool {
        false
    }
}

struct Reads {
    answer: String,
}

#[async_trait::async_trait]
impl DeliverableAnswerReads<Context> for Reads {
    type Error = std::io::Error;
    type Answer = String;
    type TaskAgent = Task;
    type Lineage = ();

    async fn check_agent(&self, _: &Caller, _: &AgentId) -> Result<(), Self::Error> {
        Ok(())
    }

    async fn final_answer(
        &self,
        _: &Caller,
        _: Option<&Context>,
        _: Option<&str>,
        _: &AgentId,
        answer: u64,
    ) -> Result<String, Self::Error> {
        assert_eq!(answer, 5);
        Ok(self.answer.clone())
    }

    async fn validate_final_answer(&self, answer: &String) -> Result<(), Self::Error> {
        assert_eq!(answer, &self.answer);
        Ok(())
    }

    fn answer_turn(&self, _: &String) -> u64 {
        TURN
    }
    fn answer_content<'a>(&self, answer: &'a String) -> &'a str {
        answer
    }

    async fn require_owned_final_answer(
        &self,
        _: &Caller,
        _: &AgentId,
        answer: u64,
    ) -> Result<(), Self::Error> {
        assert_eq!(answer, 5);
        Ok(())
    }

    async fn lineage(&self, _: &Caller, _: &AgentId) -> Result<(), Self::Error> {
        Ok(())
    }

    fn runtime_lineage<'a>(&self, _: &'a ()) -> DeliverableRuntimeLineage<'a> {
        DeliverableRuntimeLineage {
            worktree_path: "/home/cma/worktree",
            identity: runtime_identity(),
        }
    }

    async fn task_agent(&self, _: &Caller, _: &AgentId) -> Result<Task, Self::Error> {
        Ok(Task {
            id: task_id(),
            revision: 7,
            confirmed: false,
        })
    }
}

#[derive(Debug, thiserror::Error)]
enum FileFailure {
    #[error("fixture file not found")]
    Missing,
    #[error("invalid fixture file path")]
    Invalid,
}

#[derive(Default)]
struct Files {
    requested: Mutex<Vec<(String, u64)>>,
    changed: AtomicBool,
}

#[async_trait::async_trait]
impl DeliverableFiles<Context> for Files {
    type Error = FileFailure;
    type Receipt = Vec<u8>;

    async fn check_read(
        &self,
        _: &Caller,
        _: Option<&Context>,
        _: Option<&str>,
        _: &AgentId,
        path: &str,
    ) -> Result<(), FileFailure> {
        if path == PATH {
            Ok(())
        } else {
            Err(FileFailure::Missing)
        }
    }

    async fn read(
        &self,
        _: &Caller,
        _: Option<&Context>,
        _: Option<&str>,
        _: &AgentId,
        path: &str,
        max_bytes: u64,
    ) -> Result<Vec<u8>, FileFailure> {
        self.requested
            .lock()
            .unwrap()
            .push((path.into(), max_bytes));
        if path != PATH {
            return Err(FileFailure::Missing);
        }
        Ok(if self.changed.load(Ordering::Relaxed) {
            b"y"
        } else {
            b"x"
        }
        .to_vec())
    }

    fn receipt<'a>(&self, _: &'a Vec<u8>) -> (&'a str, u64, &'a str) {
        (PATH, 1, DIGEST)
    }
    fn content(&self, receipt: &Vec<u8>) -> Result<Vec<u8>, FileFailure> {
        Ok(receipt.clone())
    }
}

fn runtime_identity() -> DeliverableRuntimeIdentity<'static> {
    DeliverableRuntimeIdentity {
        sandbox_id: "sandbox",
        sandbox_created_at: "sandbox-created",
        workspace_id: "workspace",
        worktree_id: "worktree",
        agent_created_at: "agent-created",
        creation_fingerprint: "creation",
        conversation: Some("conversation"),
        runtime: Some(DeliverableRuntimeBinding {
            boot_id: Some("boot"),
            runtime_id: "runtime",
            runtime_version: "version",
            provision_generation: Some(1),
            bound_at: "bound",
        }),
    }
}

struct Auth {
    owner: SubjectId,
    agent: AgentId,
    calls: AtomicUsize,
    changed: AtomicBool,
}

struct RuntimeObservation {
    owner: SubjectId,
    agent: AgentId,
    revision: usize,
}

#[async_trait::async_trait]
impl DeliverableRuntimeAuth for Auth {
    type Identity = RuntimeObservation;

    async fn authenticate(
        &self,
        credential: &str,
    ) -> Result<RuntimeObservation, DeliverableRuntimeRefusal> {
        assert_eq!(credential, "fixture");
        let call = self.calls.fetch_add(1, Ordering::Relaxed);
        let revision = if self.changed.load(Ordering::Relaxed) {
            call
        } else {
            0
        };
        Ok(RuntimeObservation {
            owner: self.owner.clone(),
            agent: self.agent.clone(),
            revision,
        })
    }

    fn requester<'a>(&self, identity: &'a RuntimeObservation) -> DeliverableRuntimeRequester<'a> {
        DeliverableRuntimeRequester {
            owner: &identity.owner,
            agent_id: &identity.agent,
            identity: runtime_identity(),
        }
    }

    fn matches_readback(&self, first: &RuntimeObservation, second: &RuntimeObservation) -> bool {
        first.revision == second.revision
    }
}

struct Task {
    id: AgentCommandId,
    revision: u64,
    confirmed: bool,
}

impl DeliverableTask for Task {
    type Summary = bool;

    fn id(&self) -> &AgentCommandId {
        &self.id
    }
    fn turn_sequence(&self) -> u64 {
        TURN
    }
    fn confirmed(&self, _: &AnswerDeliverableReading) -> bool {
        self.confirmed
    }

    fn accept_delivery(&mut self, reading: &AnswerDeliverableReading, _: &str) -> bool {
        assert_eq!(reading.answer_id, "event:5");
        assert_eq!(reading.item.status, DeliverableStatus::Ready);
        self.confirmed = true;
        true
    }

    fn summary(&self) -> bool {
        self.confirmed
    }
}

impl DeliverableTaskAgent for Task {
    type Task = Self;

    fn task(&mut self) -> Option<&mut Self> {
        Some(self)
    }
    fn revision(&self) -> u64 {
        self.revision
    }
    fn set_revision(&mut self, revision: u64) {
        self.revision = revision;
    }
}

#[derive(Default)]
struct Tasks {
    writes: Mutex<Vec<(u64, u64, bool)>>,
}

#[async_trait::async_trait]
impl DeliverableTaskStore for Tasks {
    type Agent = Task;

    async fn save_agent(&self, revision: u64, agent: Task) -> DeliverableTaskSave {
        let mut writes = self.writes.lock().unwrap();
        writes.push((revision, agent.revision, agent.confirmed));
        if writes.len() == 1 {
            DeliverableTaskSave::Conflict
        } else {
            DeliverableTaskSave::Saved
        }
    }
}

fn task_id() -> AgentCommandId {
    AgentCommandId("task".into())
}

fn fixture(
    owner: &Caller,
    agent: &AgentId,
) -> (
    Arc<AnswerDeliverableService<Ports>>,
    Arc<Files>,
    Arc<Tasks>,
    String,
) {
    let reference = DeliverableReference {
        agent_id: agent.clone(),
        resource: DeliverableResource::LiveFile { path: PATH.into() },
        name: "result.txt".into(),
        media_type: "application/octet-stream".into(),
        size_bytes: 1,
        sha256: DIGEST.into(),
    };
    let (_, artifacts) = ArtifactFixture::service(owner, agent);
    let files = Arc::new(Files::default());
    let tasks = Arc::new(Tasks::default());
    let service = AnswerDeliverableService::<Ports>::new(
        Arc::new(Reads {
            answer: reference.marker().unwrap(),
        }),
        artifacts,
    )
    .with_files(files.clone())
    .with_task_store(tasks.clone());
    (service, files, tasks, reference.id().unwrap())
}

#[tokio::test]
async fn answer_deliverable_service_binds_downloads_and_task_writes() {
    let owner = owner();
    let agent = AgentId("agent".into());
    let (service, files, tasks, id) = fixture(&owner, &agent);
    let access = DeliverableAccess {
        caller: &owner,
        context: None,
        credential: None,
        document_token: None,
    };
    assert!(matches!(
        service.read_item(&access, &agent, 5, "unknown", true).await,
        Err(DeliverableError::NotFound)
    ));
    assert!(files.requested.lock().unwrap().is_empty());

    let item = service
        .read_item(&access, &agent, 5, &id, true)
        .await
        .unwrap();
    assert_eq!(item.item.id, id);
    assert_eq!(item.item.status, DeliverableStatus::Ready);
    assert_eq!(
        service.download(&access, &agent, 5, &id).await.unwrap().1,
        b"x"
    );
    files.changed.store(true, Ordering::Relaxed);
    assert!(matches!(
        service.download(&access, &agent, 5, &id).await,
        Err(DeliverableError::Changed)
    ));
    files.changed.store(false, Ordering::Relaxed);

    let unknown = AgentCommandId("other-task".into());
    assert!(matches!(
        service
            .confirm_task_delivery(&access, &agent, &unknown, 5, &id)
            .await,
        Err(DeliverableError::NotFound)
    ));
    assert!(tasks.writes.lock().unwrap().is_empty());
    assert!(service
        .confirm_task_delivery(&access, &agent, &task_id(), 5, &id)
        .await
        .unwrap());
    assert_eq!(*tasks.writes.lock().unwrap(), [(7, 8, true), (7, 8, true)]);
}

#[tokio::test]
async fn answer_deliverable_service_rechecks_runtime_after_rooted_file_reads() {
    let owner = owner();
    let agent = AgentId("agent".into());
    let (service, files, _, _) = fixture(&owner, &agent);
    let auth = Auth {
        owner: owner.subject,
        agent,
        calls: AtomicUsize::new(0),
        changed: AtomicBool::new(false),
    };
    let document = DeliverableResource::Document {
        id: "document".into(),
        revision: 1,
    };
    assert!(matches!(
        service.describe_for_agent(&auth, "fixture", document).await,
        Err(DeliverableError::Invalid)
    ));
    assert_eq!(auth.calls.load(Ordering::Relaxed), 0);

    let requested = DeliverableResource::LiveFile {
        path: "./result.txt".into(),
    };
    let result = service
        .describe_for_agent(&auth, "fixture", requested.clone())
        .await
        .unwrap();
    assert_eq!(
        result.reference.resource,
        DeliverableResource::LiveFile { path: PATH.into() }
    );
    let requested_paths: Vec<_> = files
        .requested
        .lock()
        .unwrap()
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    assert_eq!(requested_paths, ["result.txt", PATH, PATH]);
    assert_eq!(auth.calls.load(Ordering::Relaxed), 2);

    auth.changed.store(true, Ordering::Relaxed);
    assert!(matches!(
        service
            .describe_for_agent(&auth, "fixture", requested)
            .await,
        Err(DeliverableError::NotFound)
    ));
    assert_eq!(auth.calls.load(Ordering::Relaxed), 4);
}
