use super::create_admission;
use super::credential_issuance::issuance;
use super::played_server::{self, page, refused, take, Server};
use super::retained_decisions;
use super::retained_revive_readback::revive;
use cma_core_store::credential_issuance::{
    admission::ISSUANCE_COUNTER, admission_rules::IssuingOperation, issued::*, issued_rules::*,
    record::document, CredentialIssuance, IssuanceIdentity, IssuanceState,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_operation_runner::fenced_timeout::OperationContext;
use cma_sandbox_domain::{lease::MajorOpKind, outbox_debt::PreparedMintIdentity, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialAuthority, SandboxCredentialSource, SandboxStatus,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Document};
use mongodb::{Client, Collection};
use serde::Deserialize;

const KEY: &str = "nyxid_key";

/// A sealed credential in clear text, so that a test can change each field.
#[derive(Clone, Deserialize)]
struct Row {
    sandbox: String,
    owner: String,
    generation: i64,
    source: SandboxCredentialSource,
    key: String,
    #[serde(default)]
    damaged: bool,
}

struct Opened {
    sandbox: SandboxId,
    owner: SubjectId,
    source: SandboxCredentialSource,
    authority: SandboxCredentialAuthority,
}

struct Vault;

impl CredentialVault for Vault {
    type Sealed = Row;
    type Opened = Opened;

    fn sealed(row: &Row) -> SealedCredential<'_> {
        SealedCredential {
            sandbox: &row.sandbox,
            owner: &row.owner,
            generation: row.generation,
            source: &row.source,
            key: &row.key,
        }
    }

    fn open(&self, row: Row) -> Result<Opened, String> {
        if row.damaged {
            return Err("no secret".into());
        }
        Ok(Opened {
            sandbox: SandboxId(row.sandbox),
            owner: SubjectId(row.owner),
            source: row.source,
            authority: authority(row.generation.unsigned_abs(), &row.key),
        })
    }

    fn opened<'c>(credential: &'c Opened, sandbox: &Sandbox) -> OpenedCredential<'c> {
        OpenedCredential {
            sandbox: &credential.sandbox,
            owner: &credential.owner,
            source: &credential.source,
            authority: &credential.authority,
            fits_connection: sandbox.name == "lifecycle",
        }
    }
}

fn authority(generation: u64, key: &str) -> SandboxCredentialAuthority {
    SandboxCredentialAuthority {
        generation,
        provider_key_id: key.into(),
        provider_state_version: 1,
        issued_at: "2027-01-01T00:00:00Z".into(),
        expires_at: "2027-02-01T00:00:00Z".into(),
        grant_fingerprint: "f".repeat(64),
    }
}

fn sealed(generation: i64) -> Document {
    doc! {
        "_id": format!("sbx_lifecycle:{generation:020}"), "sandbox": "sbx_lifecycle",
        "owner": "owner", "generation": generation, "source": {"kind": "managed"}, "key": KEY,
    }
}

struct Fixture {
    client: Client,
    server: Server,
    sandboxes: Collection<Document>,
    intents: Collection<Document>,
    credentials: Collection<Row>,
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
        }
    }

    fn rows(&self) -> IssuedCredentials<'_, Vault> {
        IssuedCredentials {
            sandboxes: &self.sandboxes,
            intents: &self.intents,
            credentials: &self.credentials,
            vault: &Vault,
            valid_key: |key| key == KEY,
        }
    }

    fn find(&self, collection: &'static str, rows: Vec<Document>) {
        self.server.lock().unwrap().find(collection, page(rows));
    }

    async fn of_revive(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
    ) -> Result<ReviveIssuanceDisposition, ApplyError> {
        let mut session = self.client.start_session().await.unwrap();
        self.rows().of_revive(&mut session, sandbox, ctx, 2).await
    }

    async fn of_create(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        authority: &SandboxCredentialAuthority,
    ) -> Result<PreparedMintIdentity, ApplyError> {
        let mut session = self.client.start_session().await.unwrap();
        self.rows()
            .of_create(&mut session, sandbox, ctx, authority)
            .await
    }
}

fn rollback() -> OperationContext {
    let mut ctx = revive();
    ctx.lease.phase = OpExecPhase::FencingRollback;
    ctx
}

fn issued(ctx: &OperationContext, generation: u64, state: IssuanceState) -> CredentialIssuance {
    CredentialIssuance {
        operation_id: ctx.keys().credential_issuance_key().as_str().into(),
        sandbox_id: SandboxId("sbx_lifecycle".into()),
        owner: SubjectId("owner".into()),
        generation,
        original_fence: ctx.lease.originating_fence(),
        state,
        ..issuance()
    }
}

fn conflicts<T>(result: &Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

fn damaged<T>(result: &Result<T, ApplyError>) -> bool {
    matches!(
        result,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    )
}

#[tokio::test]
async fn a_rollback_reads_only_the_sandbox_that_it_holds() {
    let fixture = Fixture::new().await;
    let sandbox = retained_decisions::sandbox();
    let ctx = rollback();
    assert!(conflicts(&fixture.of_revive(&sandbox, &ctx).await));
    let sent = take(&fixture.server);
    let [read] = sent.as_slice() else {
        panic!("nothing is read after a lost Sandbox: {sent:?}")
    };
    assert_eq!(read.get_str("find").ok(), Some("sandboxes"));
    let text = read.get_document("filter").unwrap().to_string();
    for part in [
        "sbx_lifecycle",
        "reviving",
        "fencing_rollback",
        &ctx.lease.op_id,
        "record.credential",
        "$op_revive_credential_renewal",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }

    // An operation that is no rollback reads nothing at all.
    assert!(conflicts(&fixture.of_revive(&sandbox, &revive()).await));
    assert!(take(&fixture.server).is_empty());

    fixture.server.lock().unwrap().find("sandboxes", refused());
    assert!(matches!(
        fixture.of_revive(&sandbox, &ctx).await,
        Err(ApplyError::Driver(_))
    ));
}

#[tokio::test]
async fn a_rolled_back_revive_names_what_it_issued() {
    let fixture = Fixture::new().await;
    let sandbox = retained_decisions::sandbox();
    let ctx = rollback();
    let read = async |intents: Vec<Document>, credentials: Vec<Document>| {
        fixture.find("sandboxes", vec![doc! {ISSUANCE_COUNTER: 1_i64}]);
        fixture.find("issuances", intents);
        fixture.find("credentials", credentials);
        let answer = fixture.of_revive(&sandbox, &ctx).await;
        fixture.server.lock().unwrap().finds.clear();
        answer
    };
    let row = |generation, state| document(&issued(&ctx, generation, state)).unwrap();
    use IssuanceState::{Accepted, Unknown};
    let operation = issued(&ctx, 2, Unknown).operation_id;

    assert!(conflicts(&read(vec![], vec![]).await));
    assert_eq!(
        read(vec![row(1, Accepted)], vec![]).await.unwrap(),
        ReviveIssuanceDisposition::NoDispatch
    );
    assert_eq!(
        read(vec![row(2, Unknown)], vec![]).await.unwrap(),
        ReviveIssuanceDisposition::Unknown {
            mint_op_id: operation,
            provider_identity: "b".repeat(64),
            request_digest: "c".repeat(64),
        }
    );
    assert_eq!(
        read(vec![row(2, Accepted)], vec![sealed(2)]).await.unwrap(),
        ReviveIssuanceDisposition::Accepted {
            provider_identity: "b".repeat(64),
            provider_key_id: KEY.into(),
        }
    );
    // An accepted issuance without its own stored key proves nothing.
    assert!(conflicts(&read(vec![row(2, Accepted)], vec![]).await));
    assert!(conflicts(
        &read(vec![row(2, Accepted)], vec![sealed(3)]).await
    ));
    assert!(damaged(
        &read(vec![doc! {"_id": "sbx_lifecycle"}], vec![]).await
    ));

    fixture.find("sandboxes", vec![doc! {"_id": "sbx_lifecycle"}]);
    assert_eq!(
        fixture.of_revive(&sandbox, &ctx).await.unwrap(),
        ReviveIssuanceDisposition::NoDispatch
    );
}

#[tokio::test]
async fn a_create_names_the_request_of_its_credential() {
    let fixture = Fixture::new().await;
    let mut sandbox = retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.retired_at = None;
    sandbox.credential.key_generation = 0;
    let ctx = create_admission::started(&sandbox);
    let published = authority(1, KEY);
    let read = async |intent: Document, credentials: Vec<Document>| {
        fixture.find("issuances", vec![intent]);
        fixture.find("credentials", credentials);
        let answer = fixture.of_create(&sandbox, &ctx, &published).await;
        fixture.server.lock().unwrap().finds.clear();
        answer
    };
    let accepted = || document(&issued(&ctx, 1, IssuanceState::Accepted)).unwrap();
    assert_eq!(
        read(accepted(), vec![sealed(1)]).await.unwrap(),
        PreparedMintIdentity {
            provider_identity: "b".repeat(64),
            request_digest: "c".repeat(64),
        }
    );
    let unknown = document(&issued(&ctx, 1, IssuanceState::Unknown)).unwrap();
    assert!(conflicts(&read(unknown, vec![sealed(1)]).await));
    assert!(conflicts(&read(accepted(), vec![]).await));
    let mut other = sealed(1);
    other.insert("key", "another");
    assert!(conflicts(&read(accepted(), vec![other]).await));
    let mut closed = sealed(1);
    closed.insert("damaged", true);
    assert!(damaged(&read(accepted(), vec![closed]).await));

    take(&fixture.server);
    let second = authority(2, KEY);
    assert!(conflicts(&fixture.of_create(&sandbox, &ctx, &second).await));
    assert!(take(&fixture.server).is_empty());
}

#[test]
fn only_the_rollback_of_a_revive_reads_its_credential() {
    const REVIVE: RolledBackRevive = RolledBackRevive {
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::FencingRollback,
        same_sandbox: true,
        generations: (2, Some(2)),
        managed: true,
    };
    assert!(rollback_reads_mint(REVIVE));
    let changes: [fn(&mut RolledBackRevive); 6] = [
        |revive| revive.kind = MajorOpKind::ProvisionSandbox,
        |revive| revive.phase = OpExecPhase::Executing,
        |revive| revive.same_sandbox = false,
        |revive| revive.generations.1 = Some(3),
        |revive| revive.generations.1 = None,
        |revive| revive.managed = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut revive = REVIVE;
        change(&mut revive);
        assert!(!rollback_reads_mint(revive), "{place}");
    }
}

fn mint(identity: &IssuanceIdentity, state: IssuanceState) -> StoredMint<'_> {
    StoredMint {
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        generations: (2, 2),
        operations: ("mint", "mint"),
        fences: (4, 4),
        identity,
        state,
    }
}

/// Each way in which a stored issuance belongs to somebody else.
const FOREIGN: [fn(&mut StoredMint<'_>); 5] = [
    |mint| mint.sandboxes.1 = "sbx_two",
    |mint| mint.owners.1 = "other",
    |mint| mint.generations.1 = 1,
    |mint| mint.operations.1 = "other",
    |mint| mint.fences.1 = 5,
];

fn request(identity: &IssuanceIdentity) -> (&String, &String) {
    match identity {
        IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } => (provider_identity, request_digest),
        IssuanceIdentity::LegacyUnobserved => panic!("the fixture records its request"),
    }
}

#[test]
fn a_revive_revokes_only_its_own_issuance() {
    use IssuanceState::{Accepted, Unknown};
    let identity = issuance().identity;
    let (provider_identity, request_digest) = request(&identity);
    assert_eq!(
        revived_mint(mint(&identity, Unknown)),
        RevivedMint::Unknown {
            provider_identity,
            request_digest
        }
    );
    assert_eq!(
        revived_mint(mint(&identity, Accepted)),
        RevivedMint::Accepted { provider_identity }
    );
    let mut older = mint(&identity, Accepted);
    older.generations = (1, 2);
    older.operations.0 = "other";
    assert_eq!(revived_mint(older), RevivedMint::NoDispatch);
    older.owners.0 = "other";
    assert_eq!(revived_mint(older), RevivedMint::Conflict);
    for (place, change) in FOREIGN.into_iter().enumerate() {
        for state in [Unknown, Accepted] {
            let mut foreign = mint(&identity, state);
            change(&mut foreign);
            assert_eq!(revived_mint(foreign), RevivedMint::Conflict, "{place}");
        }
    }
    let unobserved = IssuanceIdentity::LegacyUnobserved;
    for state in [Unknown, Accepted] {
        let result = revived_mint(mint(&unobserved, state));
        assert_eq!(result, RevivedMint::Conflict);
    }
}

#[test]
fn a_revive_names_only_its_own_key() {
    const SEALED: SealedMint<'_> = SealedMint {
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        generations: (2, 2),
        same_source: true,
        key_valid: true,
    };
    assert!(sealed_mint_named(SEALED));
    let changes: [fn(&mut SealedMint<'_>); 6] = [
        |sealed| sealed.sandboxes.0 = "sbx_two",
        |sealed| sealed.owners.0 = "other",
        |sealed| sealed.generations.0 = 3,
        |sealed| sealed.generations = (-1, u64::MAX),
        |sealed| sealed.same_source = false,
        |sealed| sealed.key_valid = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut sealed = SEALED;
        change(&mut sealed);
        assert!(!sealed_mint_named(sealed), "{place}");
    }

    let sandbox = retained_decisions::sandbox();
    let source = sandbox.credential.source.clone();
    let stored = SealedCredential {
        sandbox: "sbx_lifecycle",
        owner: "owner",
        generation: 2,
        source: &source,
        key: KEY,
    };
    assert!(sealed_mint_matches(&sandbox, 2, &stored, |key| key == KEY));
    assert!(!sealed_mint_matches(&sandbox, 2, &stored, |_| false));
    assert!(!sealed_mint_matches(&sandbox, 1, &stored, |_| true));
    let supplied = SandboxCredentialSource::Provided {
        key_sha256: "a".repeat(64),
    };
    let foreign = SealedCredential {
        source: &supplied,
        ..stored
    };
    assert!(!sealed_mint_matches(&sandbox, 2, &foreign, |_| true));
}

#[test]
fn only_an_executing_create_reads_its_credential() {
    let create = |phase, same_sandbox| IssuingOperation::Create {
        kind: MajorOpKind::ProvisionSandbox,
        phase,
        same_sandbox,
        pending: false,
    };
    let running = create(OpExecPhase::Executing, true);
    assert!(create_reads_mint(running, 1, true));
    assert!(!create_reads_mint(running, 1, false));
    assert!(!create_reads_mint(running, 2, true));
    assert!(!create_reads_mint(
        create(OpExecPhase::Executing, false),
        1,
        true
    ));
    assert!(!create_reads_mint(
        create(OpExecPhase::FencingRollback, true),
        1,
        true
    ));
}

#[test]
fn a_create_names_only_its_accepted_request() {
    use IssuanceState::{Accepted, Unknown};
    let identity = issuance().identity;
    assert_eq!(
        created_mint(mint(&identity, Accepted)),
        Some(request(&identity))
    );
    assert_eq!(created_mint(mint(&identity, Unknown)), None);
    let unobserved = IssuanceIdentity::LegacyUnobserved;
    assert_eq!(created_mint(mint(&unobserved, Accepted)), None);
    for (place, change) in FOREIGN.into_iter().enumerate() {
        let mut foreign = mint(&identity, Accepted);
        change(&mut foreign);
        assert_eq!(created_mint(foreign), None, "{place}");
    }
    let mut older = mint(&identity, Accepted);
    older.generations.0 = 1;
    assert_eq!(created_mint(older), None);
}

#[test]
fn a_create_publishes_only_its_stored_credential() {
    const OPENED: OpenedMint<'_> = OpenedMint {
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        same_source: true,
        same_authority: true,
        fits_connection: true,
    };
    assert!(opened_mint_published(OPENED));
    let changes: [fn(&mut OpenedMint<'_>); 5] = [
        |opened| opened.sandboxes.0 = "sbx_two",
        |opened| opened.owners.0 = "other",
        |opened| opened.same_source = false,
        |opened| opened.same_authority = false,
        |opened| opened.fits_connection = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut opened = OPENED;
        change(&mut opened);
        assert!(!opened_mint_published(opened), "{place}");
    }

    let sandbox = retained_decisions::sandbox();
    let published = authority(1, KEY);
    let stored = authority(1, "another");
    let credential = |authority| OpenedCredential {
        sandbox: &sandbox.id,
        owner: &sandbox.owner,
        source: &sandbox.credential.source,
        authority,
        fits_connection: true,
    };
    assert!(opened_mint_matches(
        &sandbox,
        &published,
        &credential(&published)
    ));
    assert!(!opened_mint_matches(
        &sandbox,
        &published,
        &credential(&stored)
    ));
}
