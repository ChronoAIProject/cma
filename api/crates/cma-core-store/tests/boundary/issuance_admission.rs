use super::create_admission;
use super::credential_issuance::issuance;
use super::image_update_followup::driver_error;
use super::phase_write::Measured;
use super::played_server::{self, aborted, page, refused, take, uncertain, Server};
use super::retained_decisions;
use super::retained_revive_readback::revive;
use cma_core_store::credential_issuance::{
    admission::*,
    admission_rules::*,
    record::{corrupt, document, unavailable, IssuanceWriteError},
    CredentialCustodyError, CredentialIssuance, IssuanceIdentity, IssuanceState,
};
use cma_core_store::guarded::{GuardedWriteError, TransitionOutcome};
use cma_core_store::outbox_debt_storage::WriterError;
use cma_core_store::sandbox_transactions::{
    phase_write_rules::{MeasuredOutcome, PhaseResult},
    takeover_guards::{MintIntent, MintState},
    ApplyError,
};
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::OperationContext;
use cma_sandbox_domain::{
    lease::MajorOpKind,
    outbox_debt::{DispatchReservation, GuardRef, PreparedMintIdentity},
    OpExecPhase,
};
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox, SandboxStatus};
use layer2_core::{DeterministicKeyTree, SandboxId, SubjectId};
use mongodb::bson::{doc, serialize_to_document, Bson, Document};
use mongodb::{Client, ClientSession, Collection};
use std::sync::{Arc, Mutex};

const TRANSIENT: &str = "TransientTransactionError";
const UNKNOWN: &str = "UnknownTransactionCommitResult";
const MEMBER: &str = "member-a";

/// What the other owners answer, and what they were asked.
#[derive(Clone)]
struct Owners {
    measured: Measured,
    started: Arc<Mutex<Vec<MajorOpKind>>>,
    guards: Arc<Mutex<Vec<(GuardRef, PreparedMintIdentity)>>>,
    guard: fn() -> Result<bool, IssuanceWriteError>,
    active: fn() -> Result<TransitionOutcome, IssuanceWriteError>,
}

/// A claim of the maintenance at this fence.
struct Claim(u64);

impl IssuanceOwners for Owners {
    type Grant = Claim;
    type Measurement = Measured;

    fn measure(&self, operation: MajorOpKind) -> Measured {
        self.started.lock().unwrap().push(operation);
        self.measured.clone()
    }

    fn admitted<'g>(
        &self,
        grant: &'g Claim,
        sandbox: &Sandbox,
        generation: u64,
    ) -> Result<AdmittedIssuance<'g>, CredentialCustodyError> {
        if grant.0 == 0 {
            return Err(unavailable("no fence"));
        }
        Ok(AdmittedIssuance {
            key: maintenance_key(sandbox, generation, grant.0),
            fence: grant.0,
            member: MEMBER,
        })
    }

    async fn write_active(
        &self,
        _: &Claim,
        sandbox: &Sandbox,
        mutation: Document,
        _: &mut ClientSession,
    ) -> Result<TransitionOutcome, IssuanceWriteError> {
        assert_eq!(sandbox.id.as_str(), "sbx_lifecycle");
        assert_eq!(mutation, doc! {"$inc": {ISSUANCE_COUNTER: 1_i64}});
        (self.active)()
    }

    async fn reserve_guard(
        &self,
        guard: &GuardRef,
        prepared: &PreparedMintIdentity,
        _: &mut ClientSession,
    ) -> Result<bool, IssuanceWriteError> {
        let request = (guard.clone(), prepared.clone());
        self.guards.lock().unwrap().push(request);
        (self.guard)()
    }
}

fn maintenance_key(sandbox: &Sandbox, generation: u64, fence: u64) -> layer2_core::DerivedOpKey {
    let operation = format!("credential-maintenance:{generation}");
    DeterministicKeyTree::new(sandbox.id.as_str(), operation, fence).credential_issuance_key()
}

struct Fixture {
    client: Client,
    server: Server,
    sandboxes: Collection<Document>,
    intents: Collection<Document>,
    credentials: Collection<Document>,
    owners: Owners,
}

impl Fixture {
    async fn new() -> Self {
        let (client, server) = played_server::start().await;
        let database = client.database(played_server::DATABASE);
        Self {
            sandboxes: database.collection("sandboxes"),
            intents: database.collection("issuances"),
            credentials: database.collection("credentials"),
            client,
            server,
            owners: Owners {
                measured: Measured::default(),
                started: Arc::default(),
                guards: Arc::default(),
                guard: || Ok(true),
                active: || Ok(TransitionOutcome::Applied),
            },
        }
    }

    fn rows(&self) -> AdmittedIssuances<'_, Document, Owners> {
        AdmittedIssuances {
            client: &self.client,
            sandboxes: &self.sandboxes,
            intents: &self.intents,
            credentials: &self.credentials,
            owners: self.owners.clone(),
        }
    }

    /// Prepare one transaction that finds no issuance and a Sandbox that never had one.
    fn untouched(&self) {
        let mut server = self.server.lock().unwrap();
        server.find("issuances", page(vec![]));
        server.find("sandboxes", page(vec![doc! {"_id": "sbx_lifecycle"}]));
    }

    async fn reserve(&self, request: &Request) -> Result<bool, CredentialCustodyError> {
        let Request {
            sandbox, intent, ..
        } = request;
        self.rows()
            .reserve(sandbox, request.authority(), intent)
            .await
    }

    async fn accept(&self, request: &Request) -> Result<bool, CredentialCustodyError> {
        let Request {
            sandbox, intent, ..
        } = request;
        let issued = IssuedCredential {
            sandbox: &sandbox.id,
            owner: &sandbox.owner,
            generation: intent.generation,
            managed: true,
            fits_connection: true,
        };
        self.rows()
            .accept(sandbox, request.authority(), intent, issued, || {
                Ok(doc! {"_id": "sealed"})
            })
            .await
    }

    fn outcomes(&self) -> Vec<MeasuredOutcome> {
        self.owners.measured.outcomes()
    }
}

/// A Sandbox with the operation that issues its next credential.
struct Request {
    sandbox: Sandbox,
    operation: Result<OperationContext, Claim>,
    intent: CredentialIssuance,
}

impl Request {
    fn authority(&self) -> IssuanceAuthority<'_, Claim> {
        match &self.operation {
            Ok(ctx) if ctx.lease.op_kind == MajorOpKind::ReviveSandbox => {
                IssuanceAuthority::Revive(ctx)
            }
            Ok(ctx) => IssuanceAuthority::Create(ctx),
            Err(claim) => IssuanceAuthority::Active(claim),
        }
    }

    fn held(sandbox: Sandbox, ctx: OperationContext) -> Self {
        let intent = CredentialIssuance {
            operation_id: ctx.keys().credential_issuance_key().as_str().into(),
            original_holder: ctx.lease.owner_member.clone(),
            original_fence: ctx.lease.originating_fence(),
            ..requested(&sandbox)
        };
        Self {
            sandbox,
            operation: Ok(ctx),
            intent,
        }
    }

    fn create() -> Self {
        let mut sandbox = retained_decisions::sandbox();
        sandbox.status = SandboxStatus::Provisioning;
        sandbox.retired_at = None;
        sandbox.credential.key_generation = 0;
        let ctx = create_admission::started(&sandbox);
        Self::held(sandbox, ctx)
    }

    fn revive() -> Self {
        Self::held(retained_decisions::sandbox(), revive())
    }

    fn active() -> Self {
        let sandbox = retained_decisions::sandbox();
        let intent = CredentialIssuance {
            operation_id: maintenance_key(&sandbox, 2, 5).as_str().into(),
            original_holder: MEMBER.into(),
            original_fence: 5,
            ..requested(&sandbox)
        };
        Self {
            sandbox,
            operation: Err(Claim(5)),
            intent,
        }
    }
}

/// The next issuance of this Sandbox without its operation.
fn requested(sandbox: &Sandbox) -> CredentialIssuance {
    CredentialIssuance {
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        generation: sandbox.credential.key_generation + 1,
        ..issuance()
    }
}

fn names(commands: &[Document]) -> Vec<String> {
    let name = |command: &Document| {
        let (name, value) = command.iter().next().unwrap();
        match value.as_str() {
            Some(collection) => format!("{name} {collection}"),
            None => name.clone(),
        }
    };
    commands.iter().map(name).collect()
}

fn update_of<'a>(commands: &'a [Document], collection: &str) -> &'a Document {
    let sent = commands
        .iter()
        .find(|command| command.get_str("update").ok() == Some(collection))
        .unwrap();
    sent.get_array("updates").unwrap()[0].as_document().unwrap()
}

/// Every key of a filter with the value that it is compared with, through all conjunctions.
fn compared(filter: &Document) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    for (key, value) in filter {
        match value.as_array() {
            Some(parts) if key == "$and" => {
                for part in parts {
                    fields.extend(compared(part.as_document().unwrap()));
                }
            }
            _ => fields.push((key.clone(), value.to_string())),
        }
    }
    fields
}

#[tokio::test]
async fn retries_write_conflict_on_start_apply_and_commit_retry() {
    let fixture = Fixture::new().await;
    for _ in 0..3 {
        fixture.untouched();
    }
    {
        let mut server = fixture.server.lock().unwrap();
        server.starts.push_back(aborted());
        server.updates.push_back(aborted());
        server.commits.push_back(aborted());
    }
    assert_eq!(fixture.reserve(&Request::create()).await, Ok(true));
    let commands = take(&fixture.server);
    let sent = names(&commands);
    let count = |name: &str| sent.iter().filter(|sent| *sent == name).count();
    assert_eq!(count("aggregate"), 4);
    assert_eq!(count("commitTransaction"), 2);
    assert_eq!(count("abortTransaction"), 2);

    // Only the failed apply reaches the issuance abort hook. A failed
    // opening barrier has its own cleanup before the driver returns.
    let terminals: Vec<_> = commands
        .iter()
        .filter(|row| row.contains_key("abortTransaction") || row.contains_key("commitTransaction"))
        .collect();
    let starts: Vec<_> = commands
        .iter()
        .filter(|row| row.contains_key("aggregate"))
        .collect();
    let aborts: Vec<_> = commands
        .iter()
        .filter(|row| row.contains_key("abortTransaction"))
        .collect();
    let commits: Vec<_> = commands
        .iter()
        .filter(|row| row.contains_key("commitTransaction"))
        .collect();
    let session = starts[0].get_document("lsid").unwrap();
    for (index, start) in starts.iter().enumerate() {
        assert_eq!(start.get_document("lsid").unwrap(), session);
        assert_eq!(start.get_i64("txnNumber").unwrap(), index as i64 + 1);
    }
    assert_eq!(terminals, [aborts[0], aborts[1], commits[0], commits[1]]);
    for (command, start) in terminals.iter().zip(starts.iter()) {
        assert_eq!(command.get_document("lsid").unwrap(), session);
        assert_eq!(
            command.get_i64("txnNumber").unwrap(),
            start.get_i64("txnNumber").unwrap()
        );
    }
    for command in &aborts {
        assert!(command.contains_key("writeConcern"));
    }
    let failed_writes: Vec<_> = commands
        .iter()
        .filter(|row| row.contains_key("update") && row.get_i64("txnNumber").ok() == Some(2))
        .collect();
    assert_eq!(failed_writes.len(), 1);
    let issuance_aborts = aborts
        .iter()
        .filter(|abort| {
            failed_writes.iter().any(|write| {
                write.get("lsid") == abort.get("lsid")
                    && write.get("txnNumber") == abort.get("txnNumber")
            })
        })
        .count();
    assert_eq!(issuance_aborts, 1);
    assert_eq!(failed_writes[0].get_document("lsid").unwrap(), session);
    assert!(!commands
        .iter()
        .any(|row| row.contains_key("update") && row.get_i64("txnNumber").ok() == Some(1)));
    use MeasuredOutcome::{Aborted, Committed};
    assert_eq!(fixture.outcomes(), [Aborted, Aborted, Aborted, Committed]);
}

#[tokio::test]
async fn never_retries_unknown_commit_or_mixed_unknown_labels() {
    let unconfirmed = [MeasuredOutcome::Unconfirmed];
    for commit in [uncertain(), refused()] {
        let fixture = Fixture::new().await;
        fixture.untouched();
        let commits = std::iter::repeat_n(commit, 40);
        fixture.server.lock().unwrap().commits.extend(commits);
        let answer = fixture.reserve(&Request::create()).await;
        assert!(matches!(
            answer,
            Err(CredentialCustodyError::Unavailable(_))
        ));
        let sent = names(&take(&fixture.server));
        assert_eq!(sent.iter().filter(|name| *name == "aggregate").count(), 1);
        assert!(!sent.contains(&"abortTransaction".into()));
        assert_eq!(fixture.outcomes(), unconfirmed);
    }

    let fixture = Fixture::new().await;
    fixture.untouched();
    let mut mixed = aborted();
    mixed.insert("errorLabels", vec![TRANSIENT, UNKNOWN]);
    fixture.server.lock().unwrap().updates.push_back(mixed);
    let answer = fixture.reserve(&Request::create()).await;
    assert!(matches!(
        answer,
        Err(CredentialCustodyError::Unavailable(_))
    ));
    let sent = names(&take(&fixture.server));
    assert_eq!(sent.iter().filter(|name| *name == "aggregate").count(), 1);
    assert!(!sent.contains(&"commitTransaction".into()));
    assert_eq!(
        sent.iter().filter(|name| *name == "abortTransaction").count(),
        1
    );
    assert_eq!(fixture.outcomes(), unconfirmed);
}

#[tokio::test]
async fn never_retries_refusals_stale_authority_or_domain_errors() {
    let refused = [MeasuredOutcome::Refused];
    let one_attempt = |fixture: &Fixture, write_concerns: &[bool]| {
        let commands = take(&fixture.server);
        let sent = names(&commands);
        assert_eq!(sent.iter().filter(|name| *name == "aggregate").count(), 1);
        assert!(!sent.contains(&"commitTransaction".into()));
        let start = commands
            .iter()
            .find(|row| row.contains_key("aggregate"))
            .unwrap();
        let session = start.get_document("lsid").unwrap();
        let transaction = start.get_i64("txnNumber").unwrap();
        assert_eq!(transaction, 1);
        let aborts: Vec<_> = commands
            .iter()
            .filter(|row| row.contains_key("abortTransaction"))
            .collect();
        assert_eq!(aborts.len(), write_concerns.len());
        for (command, expected) in aborts.iter().zip(write_concerns) {
            assert_eq!(command.get_document("lsid").unwrap(), session);
            assert_eq!(command.get_i64("txnNumber").unwrap(), transaction);
            assert_eq!(command.contains_key("writeConcern"), *expected);
        }
        // The measured refusal asks for an explicit reply before the
        // driver closes the same transaction. Both belong to one abort.
        let issuance_aborts = aborts
            .iter()
            .filter(|command| command.contains_key("writeConcern"))
            .count();
        assert_eq!(issuance_aborts, 1);
    };

    let mut fixture = Fixture::new().await;
    fixture.owners.guard = || Ok(false);
    fixture.untouched();
    assert_eq!(fixture.reserve(&Request::create()).await, Ok(false));
    one_attempt(&fixture, &[false, true]);
    assert_eq!(fixture.outcomes(), refused);

    let fixture = Fixture::new().await;
    fixture.untouched();
    fixture.server.lock().unwrap().unmatched = Some("sandboxes");
    fixture
        .server
        .lock()
        .unwrap()
        .find("sandboxes", page(vec![]));
    let answer = fixture.reserve(&Request::create()).await;
    assert_eq!(answer, Err(corrupt()));
    one_attempt(&fixture, &[false, true]);
    assert_eq!(fixture.outcomes(), refused);

    let mut fixture = Fixture::new().await;
    fixture.owners.guard = || Err(corrupt().into());
    fixture.untouched();
    let answer = fixture.reserve(&Request::create()).await;
    assert_eq!(answer, Err(corrupt()));
    one_attempt(&fixture, &[true]);
    assert_eq!(fixture.outcomes(), [MeasuredOutcome::Unconfirmed]);
}

#[tokio::test]
async fn bounded_retry_exhaustion_returns_unavailable() {
    let fixture = Fixture::new().await;
    for _ in 0..8 {
        fixture.untouched();
        fixture.server.lock().unwrap().updates.push_back(aborted());
    }
    let answer = fixture.reserve(&Request::create()).await;
    assert!(matches!(
        answer,
        Err(CredentialCustodyError::Unavailable(_))
    ));
    let sent = names(&take(&fixture.server));
    let count = |name: &str| sent.iter().filter(|sent| *sent == name).count();
    assert_eq!(count("aggregate"), 5);
    assert_eq!(count("abortTransaction"), 5);
    assert_eq!(fixture.outcomes(), [MeasuredOutcome::Aborted; 5]);
}

#[tokio::test]
async fn each_operation_writes_only_the_sandbox_that_it_holds() {
    for (request, status) in [
        (Request::create(), "provisioning"),
        (Request::revive(), "reviving"),
    ] {
        let fixture = Fixture::new().await;
        fixture.untouched();
        assert_eq!(fixture.reserve(&request).await, Ok(true));
        let sent = take(&fixture.server);
        let write = update_of(&sent, "sandboxes");
        assert_eq!(
            write.get_document("u").unwrap(),
            &doc! {"$inc": {ISSUANCE_COUNTER: 1_i64}}
        );
        let fields = compared(write.get_document("q").unwrap());
        let has = |key: &str, text: &str| {
            fields
                .iter()
                .any(|(name, value)| name == key && value.contains(text))
        };
        let ctx = request.operation.as_ref().ok().unwrap();
        assert!(has("_id", "sbx_lifecycle"), "{fields:?}");
        assert!(has("status", status), "{fields:?}");
        assert!(has("$expr", "$owner"), "{fields:?}");
        assert!(has("$expr", "$record.credential"), "{fields:?}");
        assert!(has("$expr", "$literal"), "{fields:?}");
        assert!(has("$expr", "key_generation"), "{fields:?}");
        assert!(has("$expr", "$op_lease.deadline_at_ms"), "{fields:?}");
        assert!(
            fields
                .iter()
                .any(|(_, value)| value.contains(&ctx.lease.op_id)),
            "{fields:?}"
        );
        // Only a Revive has committed a renewal that the Sandbox must still show.
        let renewed = has("$expr", "$op_revive_credential_renewal");
        assert_eq!(renewed, status == "reviving");
        assert_eq!(*fixture.owners.started.lock().unwrap(), [ctx.lease.op_kind]);
    }
}

#[tokio::test]
async fn a_request_is_staged_before_the_sandbox() {
    let request = Request::create();
    let fixture = Fixture::new().await;
    fixture.untouched();
    assert_eq!(fixture.reserve(&request).await, Ok(true));
    let sent = take(&fixture.server);
    assert_eq!(
        names(&sent),
        [
            "aggregate",
            "find issuances",
            "find sandboxes",
            "find credentials",
            "update credentials",
            "update issuances",
            "update sandboxes",
            "commitTransaction",
        ]
    );
    let write = update_of(&sent, "issuances");
    let id = request.sandbox.id.as_str();
    assert_eq!(
        write.get_document("q").unwrap(),
        &doc! {"_id": id, "record": {"$exists": false}}
    );
    assert_eq!(
        write.get_document("u").unwrap(),
        &document(&request.intent).unwrap()
    );
    assert_eq!(write.get_bool("upsert").ok(), Some(true));
    let guards = fixture.owners.guards.lock().unwrap();
    let [(guard, prepared)] = guards.as_slice() else {
        panic!("one guard is reserved")
    };
    assert_eq!(guard.mint_key.as_str(), request.intent.operation_id);
    assert_eq!(prepared.provider_identity, "b".repeat(64));
    assert_eq!(prepared.request_digest, "c".repeat(64));
}

#[tokio::test]
async fn a_request_replaces_only_a_finished_issuance() {
    let request = Request::active();
    let previous = |change: fn(&mut CredentialIssuance)| {
        let mut previous = CredentialIssuance {
            generation: 1,
            operation_id: "d".repeat(64),
            state: IssuanceState::Accepted,
            ..requested(&request.sandbox)
        };
        change(&mut previous);
        document(&previous).unwrap()
    };
    let attempt = async |row: Document| {
        let fixture = Fixture::new().await;
        fixture
            .server
            .lock()
            .unwrap()
            .find("issuances", page(vec![row]));
        let answer = fixture.reserve(&request).await;
        // The maintenance is measured by its own caller.
        assert!(fixture.outcomes().is_empty());
        assert!(fixture.owners.guards.lock().unwrap().is_empty());
        (answer, take(&fixture.server))
    };

    let (answer, sent) = attempt(previous(|_| ())).await;
    assert_eq!(answer, Ok(true));
    assert_eq!(
        update_of(&sent, "issuances").get_document("q").unwrap(),
        &doc! {"_id": "sbx_lifecycle", "record.operation_id": "d".repeat(64)}
    );

    // Without a settled debt nobody knows whether the old request issued a key.
    let (answer, sent) = attempt(previous(|row| row.state = IssuanceState::Unknown)).await;
    assert_eq!(answer, Ok(false));
    assert!(
        names(&sent).contains(&"find outbox_debts".into()),
        "{:?}",
        names(&sent)
    );
    assert!(!names(&sent).contains(&"update issuances".into()));

    let (answer, sent) = attempt(previous(|row| row.owner = SubjectId("other".into()))).await;
    assert_eq!(answer, Ok(false));
    assert!(!names(&sent).contains(&"update issuances".into()));

    let (answer, _) = attempt(doc! {"_id": "sbx_lifecycle"}).await;
    assert_eq!(answer, Err(corrupt()));
}

#[tokio::test]
async fn a_missing_issuance_needs_a_sandbox_that_never_had_one() {
    for (rows, expected) in [
        (vec![doc! {ISSUANCE_COUNTER: 0_i32}], Ok(true)),
        (vec![doc! {ISSUANCE_COUNTER: 1_i64}], Err(corrupt())),
        (vec![], Err(corrupt())),
    ] {
        let fixture = Fixture::new().await;
        fixture.server.lock().unwrap().find("sandboxes", page(rows));
        assert_eq!(fixture.reserve(&Request::create()).await, expected);
    }
}

#[tokio::test]
async fn a_result_is_staged_after_the_sandbox() {
    let request = Request::create();
    let fixture = Fixture::new().await;
    assert_eq!(fixture.accept(&request).await, Ok(true));
    let sent = take(&fixture.server);
    assert_eq!(
        names(&sent),
        [
            "aggregate",
            "update sandboxes",
            "update issuances",
            "insert credentials",
            "commitTransaction",
        ]
    );
    let write = update_of(&sent, "issuances");
    let record = |intent| document(intent).unwrap().get("record").cloned().unwrap();
    assert_eq!(
        write.get_document("q").unwrap(),
        &doc! {"_id": "sbx_lifecycle", "$expr": {
            "$eq": ["$record", {"$literal": record(&request.intent)}],
        }}
    );
    let mut accepted = request.intent.clone();
    accepted.state = IssuanceState::Accepted;
    assert_eq!(
        write.get_document("u").unwrap(),
        &document(&accepted).unwrap()
    );
    assert!(!write.get_bool("upsert").unwrap_or_default());
    // Only the request is measured.
    assert!(fixture.owners.started.lock().unwrap().is_empty());

    for lost in ["sandboxes", "issuances"] {
        let fixture = Fixture::new().await;
        fixture.server.lock().unwrap().unmatched = Some(lost);
        assert_eq!(fixture.accept(&request).await, Ok(false), "{lost}");
        let sent = names(&take(&fixture.server));
        assert!(!sent.contains(&"insert credentials".into()), "{lost}");
        assert!(!sent.contains(&"commitTransaction".into()), "{lost}");
    }

    let mut fixture = Fixture::new().await;
    fixture.owners.active = || Ok(TransitionOutcome::Superseded);
    assert_eq!(fixture.accept(&Request::active()).await, Ok(false));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable MongoDB"]
async fn issuance_writes_require_whole_values_in_mongodb() {
    use cma_core_store::retained_provider_readback::ReviveCredentialRenewal;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB URI");
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!("cma_issuance_{}", uuid::Uuid::new_v4().simple()));
    let sandboxes = database.collection::<Document>("sandboxes");
    let issuances = database.collection::<Document>("issuances");

    for (mut request, status) in [
        (Request::create(), "provisioning"),
        (Request::revive(), "reviving"),
    ] {
        {
            let ctx = request.operation.as_mut().ok().unwrap();
            ctx.lease.deadline_at_ms = i64::MAX;
            ctx.lease.lease_until_ms = i64::MAX;
        }
        let fixture = Fixture::new().await;
        assert_eq!(fixture.accept(&request).await, Ok(true));
        let sent = take(&fixture.server);
        let parent = update_of(&sent, "sandboxes");
        let predicate = parent.get_document("q").unwrap();
        let mutation = parent.get_document("u").unwrap();

        let sandbox = &request.sandbox;
        let ctx = request.operation.as_ref().ok().unwrap();
        let credential = serialize_to_document(&sandbox.credential).unwrap();
        let mut exact = doc! {
            "_id": sandbox.id.as_str(),
            "owner": sandbox.owner.as_str(),
            "record": {"credential": &credential},
            "status": status,
            "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
            "op_lease": serialize_to_document(&ctx.lease).unwrap(),
            "owner_epoch": ctx.owner_epoch as i64,
            "runtime_generation": ctx.runtime_generation as i64,
            "op_attempt": i64::from(ctx.attempt),
            "op_quiescence_target": serialize_to_document(&ctx.quiescence_target).unwrap(),
        };
        if status == "reviving" {
            let renewal = ReviveCredentialRenewal::for_next_generation(sandbox).unwrap();
            exact.insert(
                "op_revive_credential_renewal",
                serialize_to_document(&renewal).unwrap(),
            );
        }

        let mut wrapped_owner = exact.clone();
        wrapped_owner.insert("owner", vec![sandbox.owner.as_str()]);
        let mut wrapped_credential = exact.clone();
        wrapped_credential.insert("record", doc! {"credential": [&credential]});
        let mut wrapped_record = exact.clone();
        wrapped_record.insert("record", vec![doc! {"credential": &credential}]);
        let mut cases = vec![
            ("exact", exact.clone(), 1),
            ("owner array", wrapped_owner, 0),
            ("credential array", wrapped_credential, 0),
            ("Sandbox record array", wrapped_record, 0),
        ];
        if status == "reviving" {
            let renewal = exact.get("op_revive_credential_renewal").unwrap().clone();
            let mut wrapped_renewal = exact;
            wrapped_renewal.insert("op_revive_credential_renewal", vec![renewal]);
            cases.push(("renewal array", wrapped_renewal, 0));
        }
        for (case, row, matched) in cases {
            sandboxes.insert_one(row).await.unwrap();
            let result = sandboxes
                .update_one(predicate.clone(), mutation.clone())
                .await
                .unwrap();
            assert_eq!(result.matched_count, matched, "{status}, {case}");
            sandboxes.delete_many(doc! {}).await.unwrap();
        }

        let replace = update_of(&sent, "issuances");
        let exact = document(&request.intent).unwrap();
        let mut wrapped_record = exact.clone();
        let record: Bson = exact.get("record").unwrap().clone();
        wrapped_record.insert("record", vec![record]);
        for (case, row, matched) in [("exact", exact, 1), ("request array", wrapped_record, 0)] {
            issuances.insert_one(row).await.unwrap();
            let result = issuances
                .replace_one(
                    replace.get_document("q").unwrap().clone(),
                    replace.get_document("u").unwrap().clone(),
                )
                .await
                .unwrap();
            assert_eq!(result.matched_count, matched, "{status}, {case}");
            issuances.delete_many(doc! {}).await.unwrap();
        }
    }
    database.drop().await.unwrap();
}

#[tokio::test]
async fn nothing_is_sent_for_an_issuance_that_is_not_admitted() {
    let fixture = Fixture::new().await;
    let mut foreign = Request::create();
    foreign.intent.operation_id = "e".repeat(64);
    assert_eq!(fixture.reserve(&foreign).await, Err(corrupt()));
    assert_eq!(fixture.accept(&foreign).await, Err(corrupt()));
    let mut ended = Request::revive();
    if let Ok(ctx) = &mut ended.operation {
        ctx.lease.phase = OpExecPhase::FencingRollback;
    }
    assert_eq!(fixture.reserve(&ended).await, Err(corrupt()));
    let mut unfenced = Request::active();
    unfenced.operation = Err(Claim(0));
    assert_eq!(
        fixture.reserve(&unfenced).await,
        Err(unavailable("no fence"))
    );

    let request = Request::create();
    let other = SandboxId("sbx_other".into());
    let issued = IssuedCredential {
        sandbox: &other,
        owner: &request.sandbox.owner,
        generation: 1,
        managed: true,
        fits_connection: true,
    };
    let rows = fixture.rows();
    let answer = rows
        .accept(
            &request.sandbox,
            request.authority(),
            &request.intent,
            issued,
            || panic!("a foreign credential is never sealed"),
        )
        .await;
    assert_eq!(answer, Err(corrupt()));
    assert!(take(&fixture.server).is_empty());
}

#[test]
fn only_a_running_operation_issues_its_credential() {
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox, ReviveSandbox};
    let create = |kind, phase, same_sandbox, pending| IssuingOperation::Create {
        kind,
        phase,
        same_sandbox,
        pending,
    };
    let running = OpExecPhase::Executing;
    let ended = OpExecPhase::FencingRollback;
    assert!(operation_issues(
        create(ProvisionSandbox, running, true, false),
        1
    ));
    assert!(operation_issues(
        create(ClaimPreparedSandbox, running, true, false),
        1
    ));
    for (operation, generation) in [
        (create(ReviveSandbox, running, true, false), 1),
        (create(ProvisionSandbox, ended, true, false), 1),
        (create(ProvisionSandbox, running, false, false), 1),
        (create(ProvisionSandbox, running, true, true), 1),
        (create(ProvisionSandbox, running, true, false), 2),
    ] {
        assert!(!operation_issues(operation, generation), "{operation:?}");
    }
    let revive = |kind, phase, same_sandbox| IssuingOperation::Revive {
        kind,
        phase,
        same_sandbox,
    };
    assert!(operation_issues(revive(ReviveSandbox, running, true), 2));
    for operation in [
        revive(ProvisionSandbox, running, true),
        revive(ReviveSandbox, ended, true),
        revive(ReviveSandbox, running, false),
    ] {
        assert!(!operation_issues(operation, 2), "{operation:?}");
    }
    assert!(operation_issues(IssuingOperation::Maintenance, 9));
}

#[test]
fn an_admitted_issuance_is_the_next_request_of_its_operation() {
    const REQUEST: RequestedIssuance<'_> = RequestedIssuance {
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        operations: ("mint", "mint"),
        holders: ("member", "member"),
        fences: (4, 4),
        generations: (2, Some(2)),
        managed: true,
        prepared: true,
        state: IssuanceState::Unknown,
    };
    assert!(issuance_admitted(REQUEST));
    let changes: [fn(&mut RequestedIssuance<'_>); 10] = [
        |request| request.sandboxes.1 = "sbx_two",
        |request| request.owners.1 = "other",
        |request| request.operations.1 = "other",
        |request| request.holders.1 = "other",
        |request| request.fences.1 = 5,
        |request| request.generations.1 = Some(3),
        |request| request.generations.1 = None,
        |request| request.managed = false,
        |request| request.prepared = false,
        |request| request.state = IssuanceState::Accepted,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut request = REQUEST;
        change(&mut request);
        assert!(!issuance_admitted(request), "{place}");
    }
}

#[test]
fn a_previous_issuance_gives_its_place_only_when_it_is_settled() {
    const PREVIOUS: PreviousIssuance = PreviousIssuance {
        same_owner: true,
        same_operation: false,
        generation: 1,
        state: IssuanceState::Accepted,
        settled: None,
    };
    let step = |previous| reserve_step(previous, 1, 2);
    assert_eq!(step(PREVIOUS), ReserveStep::Replace);
    for (settled, expected) in [
        (None, ReserveStep::ReadSettlement),
        (Some(true), ReserveStep::Replace),
        (Some(false), ReserveStep::Refuse),
    ] {
        let state = IssuanceState::Unknown;
        let previous = PreviousIssuance {
            state,
            settled,
            ..PREVIOUS
        };
        assert_eq!(step(previous), expected);
    }
    for changed in [
        PreviousIssuance {
            same_owner: false,
            ..PREVIOUS
        },
        PreviousIssuance {
            same_operation: true,
            ..PREVIOUS
        },
        PreviousIssuance {
            generation: 2,
            ..PREVIOUS
        },
    ] {
        assert_eq!(step(changed), ReserveStep::Refuse, "{changed:?}");
    }
    // The same generation is never requested twice.
    assert_eq!(reserve_step(PREVIOUS, 1, 1), ReserveStep::Refuse);
}

#[test]
fn only_an_empty_counter_proves_that_nothing_was_issued() {
    assert!(never_issued(false, None) && never_issued(true, Some(0)));
    assert!(!never_issued(true, None) && !never_issued(true, Some(1)));
    assert!(has_never_issued(&doc! {"_id": "sbx"}));
    assert!(has_never_issued(&doc! {ISSUANCE_COUNTER: 0_i32}));
    assert!(has_never_issued(&doc! {ISSUANCE_COUNTER: 0_i64}));
    for stored in [
        doc! {ISSUANCE_COUNTER: 1_i32},
        doc! {ISSUANCE_COUNTER: 0.0},
        doc! {ISSUANCE_COUNTER: null},
        doc! {ISSUANCE_COUNTER: [0_i64]},
    ] {
        assert!(!has_never_issued(&stored), "{stored}");
    }
}

#[test]
fn an_issuance_is_written_on_one_row() {
    assert!(issuance_written(1, false) && issuance_written(0, true));
    assert!(!issuance_written(0, false) && !issuance_written(2, false));
}

#[test]
fn only_a_create_reserves_a_guard() {
    let identity = issuance().identity;
    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &identity
    else {
        panic!("the fixture records its request")
    };
    assert_eq!(
        mint_guard_request(false, &identity),
        MintGuardRequest::NotNeeded
    );
    assert_eq!(
        mint_guard_request(true, &identity),
        MintGuardRequest::Reserve {
            provider_identity,
            request_digest
        }
    );
    assert_eq!(
        mint_guard_request(true, &IssuanceIdentity::LegacyUnobserved),
        MintGuardRequest::Unrecorded
    );
}

#[test]
fn an_issuance_keeps_its_request_and_state() {
    let mut stored = CredentialIssuance {
        operation_id: "mint".into(),
        sandbox_id: SandboxId("sbx_fixture".into()),
        original_holder: "member".into(),
        original_fence: 3,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "provider".into(),
            request_digest: "digest".into(),
        },
        ..issuance()
    };
    let expected = MintIntent {
        sandbox_id: stored.sandbox_id.clone(),
        owner: stored.owner.clone(),
        operation_id: "mint".into(),
        generation: 1,
        prepared: Some(PreparedMintIdentity {
            provider_identity: "provider".into(),
            request_digest: "digest".into(),
        }),
        holder: "member".into(),
        fence: 3,
        state: MintState::Unknown,
    };
    assert_eq!(mint_intent(&stored), expected);
    stored.state = IssuanceState::Accepted;
    stored.identity = IssuanceIdentity::LegacyUnobserved;
    assert_eq!(
        mint_intent(&stored),
        MintIntent {
            prepared: None,
            state: MintState::Accepted,
            ..expected
        }
    );
    for (state, recorded) in [
        (IssuanceState::Unknown, MintState::Unknown),
        (IssuanceState::Accepted, MintState::Accepted),
    ] {
        assert_eq!(recorded_mint_state(state), recorded);
    }
}

#[test]
fn an_issuance_accepts_only_its_own_credential() {
    const CREDENTIAL: AcceptedCredential<'_> = AcceptedCredential {
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        generations: (1, 1),
        managed: true,
        fits_connection: true,
    };
    assert!(credential_accepted(CREDENTIAL));
    let changes: [fn(&mut AcceptedCredential<'_>); 5] = [
        |credential| credential.sandboxes.1 = "sbx_two",
        |credential| credential.owners.1 = "other",
        |credential| credential.generations.1 = 2,
        |credential| credential.managed = false,
        |credential| credential.fits_connection = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut credential = CREDENTIAL;
        change(&mut credential);
        assert!(!credential_accepted(credential), "{place}");
    }
}

#[test]
fn a_lost_sandbox_is_an_error_only_before_the_mint() {
    use TransitionOutcome::{Applied, StaleFence, Superseded};
    for reserves in [true, false] {
        assert_eq!(parent_staged(reserves, Applied), Staged::Written);
    }
    for lost in [StaleFence, Superseded] {
        assert_eq!(parent_staged(true, lost), Staged::AuthorityLost);
        assert_eq!(parent_staged(false, lost), Staged::Refused);
    }
}

#[test]
fn an_unknown_commit_is_never_written_again() {
    type End = IssuanceEnd<u8, u16>;
    for (end, next) in [
        (
            End::Refused { unaborted: None },
            IssuanceNext::Answer(false),
        ),
        (
            End::Refused { unaborted: Some(3) },
            IssuanceNext::Unavailable(3),
        ),
        (End::Custody(2), IssuanceNext::Refuse(2)),
        (
            End::Driver {
                transient: true,
                error: 3,
            },
            IssuanceNext::Again(3),
        ),
        (
            End::Driver {
                transient: false,
                error: 3,
            },
            IssuanceNext::Unavailable(3),
        ),
        (
            End::Sent(CommitResolution::Committed),
            IssuanceNext::Answer(true),
        ),
        (
            End::Sent(CommitResolution::Retry(3)),
            IssuanceNext::Again(3),
        ),
        (
            End::Sent(CommitResolution::Unknown(3)),
            IssuanceNext::Unavailable(3),
        ),
        (
            End::Sent(CommitResolution::Failed(3)),
            IssuanceNext::Unavailable(3),
        ),
    ] {
        assert_eq!(issuance_next(end), next);
    }
}

#[test]
fn a_failed_write_keeps_its_kind() {
    let (result, end) = failed_write(corrupt().into());
    assert_eq!(result, PhaseResult::WriteFailed { transient: false });
    assert!(matches!(end, IssuanceEnd::Custody(error) if error == corrupt()));
    for (labels, repeated) in [
        (vec![TRANSIENT], true),
        (vec![], false),
        (vec![TRANSIENT, UNKNOWN], false),
    ] {
        let (result, end) = failed_write(driver_error(&labels).into());
        let transient = repeated;
        assert_eq!(result, PhaseResult::WriteFailed { transient });
        assert!(matches!(end, IssuanceEnd::Driver { transient, .. } if transient == repeated));
    }
}

#[test]
fn each_owner_error_keeps_its_kind() {
    use IssuanceWriteError::{Custody, Driver};
    let driver = || driver_error(&[]);
    assert!(matches!(
        guarded_write(GuardedWriteError::Mongo(driver())),
        Driver(_)
    ));
    assert!(matches!(
        guarded_write(GuardedWriteError::Invalid("field".into())),
        Custody(error) if error == unavailable("field")
    ));
    assert!(matches!(
        settlement_error(ApplyError::Driver(driver())),
        Driver(_)
    ));
    let damaged = ApplyError::Domain(SandboxStoreError::Corrupt("debt".into()));
    assert!(matches!(
        settlement_error(damaged),
        Custody(CredentialCustodyError::Corrupt(text)) if text == "debt"
    ));
    let conflict = SandboxStoreError::Conflict;
    let text = conflict.to_string();
    assert!(matches!(
        settlement_error(ApplyError::Domain(conflict)),
        Custody(CredentialCustodyError::Unavailable(detail)) if detail == text
    ));
}

#[test]
fn only_a_free_guard_admits_the_request() {
    assert!(matches!(
        dispatch_reserved(Ok(DispatchReservation::Reserved)),
        Ok(true)
    ));
    for refused in [
        Ok(DispatchReservation::Existing),
        Err(WriterError::StaleFence),
        Err(WriterError::Superseded),
    ] {
        assert!(matches!(dispatch_reserved(refused), Ok(false)));
    }
    let driver = mongodb::error::Error::custom("connection closed");
    assert!(matches!(
        dispatch_reserved(Err(WriterError::Mongo(driver))),
        Err(IssuanceWriteError::Driver(_))
    ));
    for error in [
        WriterError::Invalid("payload"),
        WriterError::Missing,
        WriterError::DuplicateConflict,
    ] {
        let text = error.to_string();
        assert!(matches!(
            dispatch_reserved(Err(error)),
            Err(IssuanceWriteError::Custody(CredentialCustodyError::Unavailable(detail)))
                if detail == text
        ));
    }
}
