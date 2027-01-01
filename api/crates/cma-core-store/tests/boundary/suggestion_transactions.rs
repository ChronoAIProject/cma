use super::played_server::{self, aborted, page, refused, take, uncertain, Server};
use super::suggestion_context::{finished_turn, source, Source};
use cma_core_store::suggestions::{claim::claim_filter, decode, document, rules::*};
use cma_core_store::CoreStore;
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::sandbox::suggestions::{
    work_from_turn, SuggestedReplySet, SuggestionCompletion, SuggestionObservation,
    SuggestionSource, SuggestionStatus, SuggestionUsage, SuggestionWork, STRATEGY_VERSION,
};
use layer2_core::sandbox::AgentReadError;
use mongodb::bson::{doc, Document};

const NOW: u64 = 1_788_566_402_000;

struct Fixture {
    core: CoreStore,
    server: Server,
    source: Source,
    work: SuggestionWork,
}

impl Fixture {
    async fn new() -> Self {
        let (agent, sandbox, rows) = finished_turn();
        let mut work = work_from_turn(&agent, &sandbox, &rows).unwrap();
        work.created_at_ms = NOW;
        let (client, server) = played_server::start().await;
        Self {
            core: CoreStore::new(client.database(played_server::DATABASE)),
            server,
            source: source(Ok(Some(vec![]))),
            work,
        }
    }

    /// Store this suggestion and both of its parents for the next transaction.
    fn stored(&self, work: &SuggestionWork) {
        let mut server = self.server.lock().unwrap();
        server.find("agent_suggestions", page(vec![document(work).unwrap()]));
        server.find("agents", page(vec![doc! {"row": "agent"}]));
        server.find("sandboxes", page(vec![doc! {"row": "sandbox"}]));
    }

    async fn claim(&self) -> Result<Option<SuggestionWork>, AgentReadError> {
        let filter = claim_filter(None, NOW).unwrap();
        let answer = self.core.claim_suggestion(&self.source, &filter, NOW).await;
        self.server.lock().unwrap().finds.clear();
        answer
    }

    async fn complete(&self, claim: &SuggestionWork) -> Result<bool, AgentReadError> {
        let versions = doc! {"$in": [1_i64, 3_i64]};
        let answer = self
            .core
            .complete_suggestion(&self.source, claim, &result(), &versions)
            .await;
        self.server.lock().unwrap().finds.clear();
        answer
    }

    fn sent(&self) -> Vec<String> {
        played_server::sent(&self.server)
    }
}

pub(super) fn result() -> SuggestionCompletion {
    let (agent, _, _) = finished_turn();
    SuggestionCompletion {
        status: SuggestionStatus::Ready,
        set: Some(SuggestedReplySet {
            id: "set".into(),
            viewer_id: agent.owner.0.clone(),
            agent_id: agent.id.0.clone(),
            answer_id: "answer".into(),
            scope: running(NOW).scope,
            source: SuggestionSource {
                kind: "model".into(),
                version: STRATEGY_VERSION.into(),
            },
            items: Vec::new(),
        }),
        observation: SuggestionObservation {
            elapsed_ms: 7,
            usage: SuggestionUsage::default(),
            failure: None,
        },
    }
}

/// The suggestion of the finished turn after a worker has claimed it.
fn running(now: u64) -> SuggestionWork {
    let (agent, sandbox, rows) = finished_turn();
    let mut work = work_from_turn(&agent, &sandbox, &rows).unwrap();
    work.created_at_ms = now;
    assert!(work.claim(true, now));
    work
}

fn unavailable<T>(answer: &Result<T, AgentReadError>) -> bool {
    matches!(answer, Err(AgentReadError::Unavailable(_)))
}

/// The suggestion that the transaction stored.
fn written(sent: &[Document]) -> SuggestionWork {
    let updates: Vec<_> = sent
        .iter()
        .filter(|command| command.get_str("update").ok() == Some("agent_suggestions"))
        .collect();
    let [update] = updates.as_slice() else {
        panic!("one suggestion is stored: {sent:?}")
    };
    let update = update.get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    decode(update.get_document("u").unwrap()).unwrap()
}

const READS: [&str; 5] = [
    "aggregate",
    "find agent_suggestions",
    "find agents",
    "find sandboxes",
    "find agent_commands",
];

fn with(more: &[&str]) -> Vec<String> {
    READS.iter().chain(more).map(|&text| text.into()).collect()
}

#[tokio::test]
async fn a_claimed_suggestion_is_stored_before_the_model_runs() {
    let fixture = Fixture::new().await;
    fixture.stored(&fixture.work);
    let claimed = fixture.claim().await.unwrap().unwrap();
    assert_eq!(claimed.status, SuggestionStatus::Running);
    let sent = take(&fixture.server);
    assert_eq!(written(&sent), claimed);
    let read = &sent[1];
    assert_eq!(
        read.get_document("sort").unwrap(),
        &doc! {"created_at_ms": 1, "_id": 1}
    );

    // A suggestion to an earlier answer ends without the model.
    fixture.stored(&fixture.work);
    let newer = page(vec![doc! {"_id": "message"}]);
    fixture.server.lock().unwrap().find("agent_commands", newer);
    assert_eq!(fixture.claim().await.unwrap(), None);
    let ended = written(&take(&fixture.server));
    assert_eq!(ended.status, SuggestionStatus::Expired);

    // Nothing waits: the transaction ends without a write.
    assert_eq!(fixture.claim().await.unwrap(), None);
    assert_eq!(
        fixture.sent(),
        ["aggregate", "find agent_suggestions", "abortTransaction"]
    );

    // A row that cannot be read is not claimed.
    let damaged = page(vec![doc! {"_id": "damaged"}]);
    fixture
        .server
        .lock()
        .unwrap()
        .find("agent_suggestions", damaged);
    assert!(unavailable(&fixture.claim().await));
}

#[tokio::test]
async fn a_claim_repeats_only_an_aborted_transaction() {
    let fixture = Fixture::new().await;
    let end = ["update agent_suggestions", "commitTransaction"];

    // The repeated claim stays with the suggestion that the first one selected.
    fixture.stored(&fixture.work);
    fixture.stored(&fixture.work);
    fixture.server.lock().unwrap().commits.push_back(aborted());
    assert!(fixture.claim().await.unwrap().is_some());
    let sent = take(&fixture.server);
    let filters: Vec<_> = sent
        .iter()
        .filter(|command| command.get_str("find").ok() == Some("agent_suggestions"))
        .map(|command| command.get_document("filter").unwrap().get("_id"))
        .collect();
    let id = mongodb::bson::Bson::from(fixture.work.id.as_str());
    assert_eq!(filters, [None, Some(&id)]);

    // An uncertain or a refused commit is no claim, and nothing is repeated.
    for lost in [uncertain(), refused()] {
        let uncertain = lost.contains_key("errorLabels");
        {
            let mut server = fixture.server.lock().unwrap();
            // The driver itself asks for the same commit again.
            let replies = std::iter::repeat_n(lost, 40);
            server.commits.extend(replies);
        }
        fixture.stored(&fixture.work);
        assert!(unavailable(&fixture.claim().await), "{uncertain}");
        fixture.server.lock().unwrap().commits.clear();
        let mut sent = fixture.sent();
        sent.dedup();
        assert_eq!(sent, with(&end), "{uncertain}");
    }

    // Each kind of failure before the commit.
    fixture.stored(&fixture.work);
    fixture.stored(&fixture.work);
    fixture.server.lock().unwrap().updates.push_back(aborted());
    assert!(fixture.claim().await.unwrap().is_some());
    fixture.stored(&fixture.work);
    fixture.server.lock().unwrap().updates.push_back(refused());
    assert!(unavailable(&fixture.claim().await));
    fixture.server.lock().unwrap().starts.push_back(refused());
    assert!(unavailable(&fixture.claim().await));
    fixture.sent();

    // The number of attempts is limited.
    for _ in 0..9 {
        fixture.stored(&fixture.work);
        fixture.server.lock().unwrap().updates.push_back(aborted());
    }
    assert!(unavailable(&fixture.claim().await));
    let sent = fixture.sent();
    let writes = sent.iter().filter(|sent| sent.starts_with("update"));
    assert_eq!(writes.count(), 5);
}

#[tokio::test]
async fn a_result_is_stored_for_the_exact_claim() {
    let fixture = Fixture::new().await;
    let claim = running(NOW);
    fixture.stored(&claim);
    assert!(fixture.complete(&claim).await.unwrap());
    let sent = take(&fixture.server);
    let stored = written(&sent);
    assert_eq!(stored.status, SuggestionStatus::Ready);
    assert_eq!(stored.set, result().set);

    // A newer claim, a finished one and a missing row store nothing.
    let mut finished = claim.clone();
    finished.complete(true, result());
    for other in [running(NOW + 1), finished] {
        fixture.stored(&other);
        assert!(!fixture.complete(&claim).await.unwrap());
        assert_eq!(
            fixture.sent(),
            ["aggregate", "find agent_suggestions", "abortTransaction"]
        );
    }
    let missing = fixture.complete(&claim).await;
    assert!(matches!(missing, Err(AgentReadError::NotFound)));
    fixture.sent();

    // The result of an earlier answer is stored as expired, without a fence.
    fixture.stored(&claim);
    let newer = page(vec![doc! {"_id": "message"}]);
    fixture.server.lock().unwrap().find("agent_commands", newer);
    assert!(fixture.complete(&claim).await.unwrap());
    let sent = take(&fixture.server);
    let expired = written(&sent);
    assert_eq!(expired.status, SuggestionStatus::Expired);
    assert!(expired.set.is_none());
    let updates = sent.iter().filter(|sent| sent.contains_key("update"));
    assert_eq!(updates.count(), 1);

    // An aborted transaction is repeated, an uncertain commit is not.
    fixture.stored(&claim);
    fixture.stored(&claim);
    fixture.server.lock().unwrap().commits.push_back(aborted());
    assert!(fixture.complete(&claim).await.unwrap());
    fixture.stored(&claim);
    let replies = std::iter::repeat_n(uncertain(), 40);
    fixture.server.lock().unwrap().commits.extend(replies);
    assert!(unavailable(&fixture.complete(&claim).await));
}

#[tokio::test]
async fn parent_fence_writes_once_on_the_original_session() {
    let fixture = Fixture::new().await;
    let claim = running(NOW);
    fixture.stored(&claim);
    assert!(fixture.complete(&claim).await.unwrap());
    let sent = take(&fixture.server);
    let sessions: Vec<_> = sent.iter().map(|sent| sent.get("lsid")).collect();
    assert!(sessions[0].is_some());
    assert!(sessions.windows(2).all(|pair| pair[0] == pair[1]));
    let fences: Vec<_> = sent
        .iter()
        .filter(|command| {
            let target = command.get_str("update").ok();
            matches!(target, Some("agents" | "sandboxes"))
        })
        .collect();
    let [parent, agent] = fences.as_slice() else {
        panic!("each parent is fenced once: {sent:?}")
    };
    assert_eq!(parent.get_str("update").ok(), Some("sandboxes"));
    for (fence, parts) in [
        (parent, ["sbx_lifecycle", "ledger_maintenance", "active"]),
        (agent, ["agt_fixture", "sandbox_id", "ready"]),
    ] {
        let text = fence.to_string();
        for part in parts.into_iter().chain(["suggestion_completion_fence"]) {
            assert!(text.contains(part), "{part}: {text}");
        }
    }

    // A parent that moved on keeps the result out.
    for (lost, writes) in [("sandboxes", 1), ("agents", 2)] {
        fixture.stored(&claim);
        fixture.server.lock().unwrap().unmatched = Some(lost);
        assert!(!fixture.complete(&claim).await.unwrap(), "{lost}");
        let sent = fixture.sent();
        let updates = sent.iter().filter(|sent| sent.starts_with("update"));
        assert_eq!(updates.count(), writes, "{lost}");
        assert!(!sent.contains(&"update agent_suggestions".into()));
        assert!(!sent.contains(&"commitTransaction".into()));
    }
}

#[test]
fn only_admitted_owners_have_their_suggestions_claimed() {
    let due = doc! {"version": STRATEGY_VERSION, "$or": [
        {"status": "pending"}, {"status": "running", "deadline_ms": {"$lte": 9_i64}}
    ]};
    assert_eq!(claim_filter(None, 9), Some(due.clone()));
    assert_eq!(claim_filter(Some(&[]), 9), None);
    let mut listed = due;
    listed.insert("owner", doc! {"$in": ["one", "two"]});
    assert_eq!(claim_filter(Some(&["one", "two"]), 9), Some(listed));
    assert_eq!(claim_owners(None), ClaimOwners::Everyone);
    assert_eq!(claim_owners(Some(0)), ClaimOwners::Nobody);
    assert_eq!(claim_owners(Some(2)), ClaimOwners::Listed);
}

#[test]
fn a_held_suggestion_is_found_at_its_deadline() {
    let due = claimable("contextual-v3", 9);
    assert_eq!((due.waiting, due.held), ("pending", "running"));
    assert_eq!((due.strategy, due.ended_by), ("contextual-v3", 9));
}

#[test]
fn a_repeated_claim_stays_with_its_first_suggestion() {
    assert_eq!(claim_selection(None, 2), 2);
    assert_eq!(claim_selection(Some(1), 2), 1);
}

#[test]
fn only_an_acknowledged_commit_is_an_answer() {
    use SuggestionEnd::{Driver, Kept, Refused, Sent};
    type End = SuggestionEnd<u8, u16, u32>;
    let next = |end: End| suggestion_next(end);
    let sent = |resolution| next(Sent(1, resolution));
    assert_eq!(
        sent(CommitResolution::Committed),
        SuggestionNext::Answer(Some(1))
    );
    assert_eq!(sent(CommitResolution::Retry(3)), SuggestionNext::Again);
    for lost in [CommitResolution::Unknown(3), CommitResolution::Failed(3)] {
        assert_eq!(sent(lost), SuggestionNext::Unavailable(3));
    }
    assert_eq!(next(Kept { unaborted: None }), SuggestionNext::Answer(None));
    assert_eq!(
        next(Kept { unaborted: Some(3) }),
        SuggestionNext::Unavailable(3)
    );
    assert_eq!(next(Refused(2)), SuggestionNext::Refuse(2));
    let failed = |transient| {
        next(Driver {
            transient,
            error: 3,
        })
    };
    assert_eq!(failed(true), SuggestionNext::Again);
    assert_eq!(failed(false), SuggestionNext::Unavailable(3));
}

#[test]
fn only_the_running_claim_takes_a_result() {
    assert!(suggestion_still_claimed(true, true));
    assert!(!suggestion_still_claimed(true, false));
    assert!(!suggestion_still_claimed(false, true));
}

#[test]
fn an_agent_is_fenced_at_its_read_revision() {
    let largest = i64::MAX as u64;
    assert_eq!(suggestion_agent_fence(9, Some(4)), Ok((9, 4)));
    assert_eq!(suggestion_agent_fence(largest, Some(4)), Ok((i64::MAX, 4)));
    assert_eq!(
        suggestion_agent_fence(largest + 1, Some(4)),
        Err(ParentFenceRefusal::InvalidRevision)
    );
    assert_eq!(
        suggestion_agent_fence(9, None),
        Err(ParentFenceRefusal::MissingGeneration)
    );
}
