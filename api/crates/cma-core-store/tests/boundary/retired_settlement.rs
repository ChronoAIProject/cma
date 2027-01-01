use super::credential_issuance::issuance;
use super::played_server::{self, page, refused, take, Server};
use super::retained_decisions;
use cma_core_store::credential_issuance::{
    record::document, CredentialIssuance, IssuanceIdentity, IssuanceState,
};
use cma_core_store::outbox_debt_storage::{
    SealedCredentialAuthority, SealedCredentialIssuance, SealedCredentialTargetAuthority,
};
use cma_core_store::retired_credentials::settlement::*;
use cma_core_store::retired_credentials::settlement_rules::*;
use cma_core_store::retired_credentials::RetiredCredentialError;
use cma_sandbox_domain::outbox_debt::CredentialTarget;
use cma_types::CompensationDebtKind::{
    ChannelUnbind, CredentialRevoke, HomeStorageRelease, PoolClaimCleanup,
};
use layer2_core::sandbox::{
    RetirementAuthorityVersion, Sandbox, SandboxCredentialSource, SandboxStatus,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Document};
use mongodb::{Client, Collection};
use serde::Deserialize;

const KEY: &str = "nyxid_key";
const ISSUER: &str = "issuer";

fn known(key: &str) -> bool {
    key == KEY
}

fn custody<T>(result: &Result<T, RetiredCredentialError>) -> bool {
    matches!(result, Err(RetiredCredentialError::Custody))
}

fn superseded<T>(result: &Result<T, RetiredCredentialError>) -> bool {
    matches!(result, Err(RetiredCredentialError::Superseded))
}

fn stored_issuance(generation: u64, state: IssuanceState) -> CredentialIssuance {
    CredentialIssuance {
        sandbox_id: SandboxId("sbx_lifecycle".into()),
        owner: SubjectId("owner".into()),
        generation,
        state,
        ..issuance()
    }
}

/// The issuer and the request of the stored issuance.
fn request(issuance: &CredentialIssuance) -> (&str, &str) {
    match &issuance.identity {
        IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } => (provider_identity, request_digest),
        IssuanceIdentity::LegacyUnobserved => panic!("the fixture records its request"),
    }
}

fn named_key(issuer: &str) -> RetiredCredential<'_> {
    RetiredCredential {
        target: RetiredTarget::Key {
            issuer,
            valid: true,
        },
        key: Some(KEY),
        sealed: None,
        connection_ref: None,
        grant: None,
    }
}

struct Fixture {
    client: Client,
    server: Server,
    rows: RetiredCredentials,
}

impl Fixture {
    async fn new() -> Self {
        let (client, server) = played_server::start().await;
        let database = client.database(played_server::DATABASE);
        let rows = RetiredCredentials {
            sandboxes: database.collection("sandboxes"),
            issuances: database.collection("issuances"),
            materials: database.collection("materials"),
            revocations: database.collection("revocations"),
        };
        Self {
            client,
            server,
            rows,
        }
    }

    fn find(&self, collection: &'static str, rows: Vec<Document>) {
        self.server.lock().unwrap().find(collection, page(rows));
    }

    /// Settle a debt for the Sandbox that the stored row shows.
    async fn settle(
        &self,
        parent: Result<Sandbox, RetiredCredentialError>,
        credentials: &[RetiredCredential<'_>],
    ) -> Result<(), RetiredCredentialError> {
        let mut session = self.client.start_session().await.unwrap();
        let debt = RetiredDebt {
            sandbox: &SandboxId("sbx_lifecycle".into()),
            owner: &SubjectId("owner".into()),
            credentials,
        };
        let answer = self
            .rows
            .settle(&mut session, &debt, |_| parent, known)
            .await;
        self.server.lock().unwrap().finds.clear();
        answer
    }

    /// The collections that the last call read and the rows that it removed.
    fn sent(&self) -> Vec<String> {
        played_server::sent(&self.server)
    }
}

fn material(generation: i64) -> Document {
    doc! {
        "_id": format!("sbx_lifecycle:{generation:020}"), "document_schema_version": 1_i64,
        "sandbox_id": "sbx_lifecycle", "owner": "owner", "generation": generation,
        "provider_key_id": KEY,
    }
}

#[tokio::test]
async fn a_retired_sandbox_gives_up_only_the_keys_of_its_debt() {
    let fixture = Fixture::new().await;
    let accepted = stored_issuance(7, IssuanceState::Accepted);
    let issuer = request(&accepted).0;
    let sandbox = retained_decisions::sandbox;
    let ready = |generation| {
        fixture.find("sandboxes", vec![doc! {"_id": "sbx_lifecycle"}]);
        fixture.find("issuances", vec![document(&accepted).unwrap()]);
        fixture.find("materials", vec![material(generation)]);
    };

    // The owner, the retired status and the free place are part of the read.
    assert!(superseded(
        &fixture.settle(Ok(sandbox()), &[named_key(issuer)]).await
    ));
    let sent = take(&fixture.server);
    let [read] = sent.as_slice() else {
        panic!("nothing follows a lost Sandbox: {sent:?}")
    };
    assert_eq!(
        read.get_document("filter").unwrap(),
        &doc! {
            "_id": "sbx_lifecycle", "owner": "owner",
            "status": {"$in": ["retiring", "retired"]}, "owner_slot_released": true,
        }
    );

    ready(7);
    fixture
        .settle(Ok(sandbox()), &[named_key(issuer)])
        .await
        .unwrap();
    let sent = take(&fixture.server);
    let removed: Vec<_> = sent
        .iter()
        .filter(|command| command.contains_key("delete"))
        .collect();
    let [removed] = removed.as_slice() else {
        panic!("one key is removed: {sent:?}")
    };
    assert_eq!(removed.get_str("delete").ok(), Some("materials"));
    let text = removed.to_string();
    for part in ["sbx_lifecycle:00000000000000000007", "owner", KEY] {
        assert!(text.contains(part), "{part}: {text}");
    }

    // A key of another generation stays.
    ready(8);
    assert!(custody(
        &fixture.settle(Ok(sandbox()), &[named_key(issuer)]).await
    ));
    assert!(!fixture.sent().contains(&"delete materials".into()));

    // A debt that the Sandbox no longer owes reads nothing else.
    ready(7);
    let lost = Err(RetiredCredentialError::Superseded);
    assert!(superseded(
        &fixture.settle(lost, &[named_key(issuer)]).await
    ));
    assert_eq!(fixture.sent(), ["find sandboxes"]);

    // Without a named credential nothing is removed.
    ready(7);
    assert!(custody(&fixture.settle(Ok(sandbox()), &[]).await));
    assert_eq!(fixture.sent(), ["find sandboxes"]);

    // A request without a key removes nothing, but it has to agree.
    let (provider, digest) = request(&accepted);
    let mint = |digest| RetiredCredential {
        target: RetiredTarget::Mint {
            operation: &accepted.operation_id,
            issuer: provider,
            digest,
        },
        key: None,
        ..named_key(provider)
    };
    ready(7);
    fixture
        .settle(Ok(sandbox()), &[mint(digest)])
        .await
        .unwrap();
    assert_eq!(fixture.sent(), ["find sandboxes", "find issuances"]);
    ready(7);
    assert!(custody(
        &fixture.settle(Ok(sandbox()), &[mint("other")]).await
    ));
    fixture.sent();

    // An issuance of somebody else, a damaged one and a refused read stop the settlement.
    fixture.find("sandboxes", vec![doc! {"_id": "sbx_lifecycle"}]);
    let mut foreign = accepted.clone();
    foreign.owner = SubjectId("other".into());
    fixture.find("issuances", vec![document(&foreign).unwrap()]);
    assert!(custody(
        &fixture.settle(Ok(sandbox()), &[named_key(issuer)]).await
    ));
    fixture.find("sandboxes", vec![doc! {"_id": "sbx_lifecycle"}]);
    fixture.find("issuances", vec![doc! {"_id": "sbx_lifecycle"}]);
    assert!(custody(
        &fixture.settle(Ok(sandbox()), &[named_key(issuer)]).await
    ));
    fixture.server.lock().unwrap().find("sandboxes", refused());
    assert!(matches!(
        fixture.settle(Ok(sandbox()), &[named_key(issuer)]).await,
        Err(RetiredCredentialError::Mongo(_))
    ));
    assert!(!fixture.sent().contains(&"delete materials".into()));
}

#[test]
fn only_a_retired_managed_sandbox_settles_its_debt() {
    const PARENT: RetiredParent<'_> = RetiredParent {
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        status: SandboxStatus::Retired,
        managed: true,
        named: true,
    };
    assert!(retired_parent_settles(PARENT));
    assert!(retired_parent_settles(RetiredParent {
        status: SandboxStatus::Retiring,
        ..PARENT
    }));
    let changes: [fn(&mut RetiredParent<'_>); 5] = [
        |parent| parent.sandboxes.0 = "sbx_two",
        |parent| parent.owners.0 = "other",
        |parent| parent.status = SandboxStatus::Active,
        |parent| parent.managed = false,
        |parent| parent.named = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut parent = PARENT;
        change(&mut parent);
        assert!(!retired_parent_settles(parent), "{place}");
    }
}

#[test]
fn an_issuance_of_another_sandbox_settles_nothing() {
    let (one, two) = ("one", "two");
    assert!(retired_issuance_belongs((one, one), (two, two)));
    assert!(!retired_issuance_belongs((one, two), (two, two)));
    assert!(!retired_issuance_belongs((one, one), (two, one)));
}

const SEALED: SealedMint<'_> = SealedMint {
    operation: "mint",
    digest: "digest",
    generation: 7,
};

fn identity() -> IssuanceIdentity {
    IssuanceIdentity::Prepared {
        provider_identity: ISSUER.into(),
        request_digest: "digest".into(),
    }
}

fn recorded(identity: &IssuanceIdentity) -> RecordedMint<'_> {
    RecordedMint {
        operation: "mint",
        generation: 7,
        identity,
        state: IssuanceState::Accepted,
        same_grant: true,
    }
}

const OWN_KEY: RetiredTarget<'_> = RetiredTarget::Key {
    issuer: ISSUER,
    valid: true,
};
const OWN_MINT: RetiredTarget<'_> = RetiredTarget::Mint {
    operation: "mint",
    issuer: ISSUER,
    digest: "digest",
};

#[test]
fn a_key_without_a_recorded_request_has_the_generation_of_the_accepted_issuance() {
    let identity = identity();
    let own = recorded(&identity);
    let generation = |target, recorded| retired_generation(target, None, recorded);
    assert_eq!(
        generation(OWN_KEY, Some(own)),
        RetiredGeneration::Known(Some(7))
    );
    let unnamed = RetiredGeneration::Known(None);
    assert_eq!(generation(OWN_KEY, None), unnamed);
    let unknown = RecordedMint {
        state: IssuanceState::Unknown,
        ..own
    };
    assert_eq!(generation(OWN_KEY, Some(unknown)), unnamed);
    let foreign = RetiredTarget::Key {
        issuer: "other",
        valid: true,
    };
    assert_eq!(generation(foreign, Some(own)), unnamed);
    let unobserved = IssuanceIdentity::LegacyUnobserved;
    assert_eq!(generation(OWN_KEY, Some(recorded(&unobserved))), unnamed);
    let malformed = RetiredTarget::Key {
        issuer: ISSUER,
        valid: false,
    };
    assert_eq!(generation(malformed, Some(own)), RetiredGeneration::Refused);
    assert_eq!(
        retired_generation(malformed, Some(SEALED), None),
        RetiredGeneration::Refused
    );
}

#[test]
fn a_recorded_request_has_to_agree_with_the_stored_issuance() {
    let identity = identity();
    let own = recorded(&identity);
    let known = RetiredGeneration::Known(Some(7));
    for target in [OWN_KEY, OWN_MINT] {
        assert_eq!(retired_generation(target, Some(SEALED), None), known);
        assert_eq!(retired_generation(target, Some(SEALED), Some(own)), known);
    }
    let unnamed = RetiredGeneration::Known(None);
    assert_eq!(retired_generation(OWN_MINT, None, Some(own)), unnamed);
    // An issuance that shares neither generation nor request is a later one.
    let later = RecordedMint {
        operation: "later",
        generation: 8,
        ..own
    };
    assert_eq!(
        retired_generation(OWN_KEY, Some(SEALED), Some(later)),
        known
    );
    assert_eq!(retired_generation(OWN_MINT, None, Some(later)), unnamed);

    let other = IssuanceIdentity::Prepared {
        provider_identity: "other".into(),
        request_digest: "digest".into(),
    };
    let changed = IssuanceIdentity::Prepared {
        provider_identity: ISSUER.into(),
        request_digest: "other".into(),
    };
    let unobserved = IssuanceIdentity::LegacyUnobserved;
    let disagreeing = [
        RecordedMint {
            identity: &other,
            ..own
        },
        RecordedMint {
            identity: &changed,
            ..own
        },
        RecordedMint {
            identity: &unobserved,
            ..own
        },
        RecordedMint {
            same_grant: false,
            ..own
        },
        RecordedMint {
            operation: "later",
            ..own
        },
        RecordedMint {
            generation: 8,
            ..own
        },
    ];
    for (place, row) in disagreeing.into_iter().enumerate() {
        assert_eq!(
            retired_generation(OWN_KEY, Some(SEALED), Some(row)),
            RetiredGeneration::Refused,
            "{place}"
        );
    }
    // Without a recorded request the named one has to agree as well.
    for (place, row) in disagreeing.into_iter().take(4).enumerate() {
        assert_eq!(
            retired_generation(OWN_MINT, None, Some(row)),
            RetiredGeneration::Refused,
            "{place}"
        );
    }
}

#[test]
fn only_an_accepted_issuance_of_the_issuer_names_a_generation() {
    let identity = identity();
    let own = recorded(&identity);
    let unknown = RecordedMint {
        state: IssuanceState::Unknown,
        ..own
    };
    assert_eq!(accepted_generation(ISSUER, Some(own)), Some(7));
    assert_eq!(accepted_generation("other", Some(own)), None);
    assert_eq!(accepted_generation(ISSUER, Some(unknown)), None);
    assert_eq!(accepted_generation(ISSUER, None), None);
}

#[test]
fn an_issuance_is_named_by_its_request_or_its_generation() {
    let identity = identity();
    let own = recorded(&identity);
    let sealed = |operation, generation| {
        Some(SealedMint {
            operation,
            digest: "other",
            generation,
        })
    };
    assert!(names_recorded(Some(("mint", "other")), None, own));
    assert!(names_recorded(None, sealed("mint", 8), own));
    assert!(names_recorded(None, sealed("later", 7), own));
    assert!(!names_recorded(
        Some(("later", "mint")),
        sealed("later", 8),
        own
    ));
    assert!(!names_recorded(None, None, own));
}

#[test]
fn an_issuance_agrees_only_as_a_whole() {
    let identity = identity();
    let own = recorded(&identity);
    let mint = Some(("mint", "digest"));
    let agrees = |issuer, mint, sealed| agrees_with_recorded(issuer, mint, sealed, own);
    assert!(agrees(ISSUER, mint, Some(SEALED)));
    assert!(agrees(ISSUER, None, None));
    assert!(!agrees("other", mint, Some(SEALED)));
    assert!(!agrees(ISSUER, Some(("mint", "other")), Some(SEALED)));
    assert!(!agrees(ISSUER, Some(("other", "digest")), Some(SEALED)));
    let later = SealedMint {
        generation: 8,
        ..SEALED
    };
    assert!(!agrees(ISSUER, mint, Some(later)));
    let granted = RecordedMint {
        same_grant: false,
        ..own
    };
    assert!(!agrees_with_recorded(ISSUER, mint, Some(SEALED), granted));
    let unobserved = IssuanceIdentity::LegacyUnobserved;
    assert!(!agrees_with_recorded(
        ISSUER,
        None,
        None,
        recorded(&unobserved)
    ));
}

#[test]
fn a_recorded_grant_is_the_grant_of_the_issuance() {
    let grant = |granted_at_ms| RetirementAuthorityVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms,
        token_generation: None,
    };
    let mut stored = stored_issuance(7, IssuanceState::Accepted);
    stored.owner_authority = Some(grant(5));
    let operation = stored.operation_id.clone();
    let digest = request(&stored).1.to_owned();
    let issuer = request(&stored).0.to_owned();
    let credential = |grant| RetiredCredential {
        sealed: Some(SealedMint {
            operation: &operation,
            digest: &digest,
            generation: 7,
        }),
        grant,
        ..named_key(&issuer)
    };
    for agreed in [None, Some(grant(5))] {
        let generation = credential_generation(Some(&stored), &credential(agreed));
        assert_eq!(generation.unwrap(), Some(7));
    }
    let other = credential_generation(Some(&stored), &credential(Some(grant(6))));
    assert!(custody(&other));
    stored.owner_authority = None;
    let missing = credential_generation(Some(&stored), &credential(Some(grant(5))));
    assert!(custody(&missing));
}

#[derive(Deserialize)]
struct Row {
    #[serde(rename = "_id")]
    id: String,
    schema: i64,
    sandbox: String,
    owner: String,
    generation: i64,
    source: SandboxCredentialSource,
    key: String,
    version: i64,
    expires_at: String,
}

fn stored(row: &Row) -> SuppliedCredential<'_> {
    SuppliedCredential {
        id: &row.id,
        schema: row.schema,
        sandbox: &row.sandbox,
        owner: &row.owner,
        generation: row.generation,
        source: &row.source,
        key: &row.key,
        state_version: row.version,
        issued_at: "2027-01-01T00:00:00Z",
        expires_at: &row.expires_at,
        grant_fingerprint: "fingerprint",
    }
}

fn hash() -> String {
    "a".repeat(64)
}

fn supplied_sandbox() -> Sandbox {
    let mut sandbox = retained_decisions::sandbox();
    sandbox.credential.source = SandboxCredentialSource::Provided { key_sha256: hash() };
    sandbox
}

fn supplied(generation: i64) -> Document {
    doc! {
        "_id": format!("sbx_lifecycle:{generation:020}"), "schema": 1_i64, "sandbox": "sbx_lifecycle",
        "owner": "owner", "generation": generation, "key": format!("provided-{}", hash()),
        "source": {"kind": "provided", "key_sha256": hash()}, "version": 1_i64, "expires_at": "",
    }
}

#[tokio::test]
async fn a_supplied_credential_is_removed_as_one_whole_row() {
    let fixture = Fixture::new().await;
    let database = fixture.client.database(played_server::DATABASE);
    let materials: Collection<Row> = database.collection("materials");
    let revocations: Collection<Document> = database.collection("revocations");
    let remove = async |sandbox: &Sandbox| {
        let mut session = fixture.client.start_session().await.unwrap();
        let rows = SuppliedCredentials {
            materials: &materials,
            revocations: &revocations,
            stored,
        };
        let answer = rows.remove(&mut session, sandbox).await;
        fixture.server.lock().unwrap().finds.clear();
        answer
    };
    let sandbox = supplied_sandbox();

    fixture.find("materials", vec![supplied(1), supplied(2)]);
    remove(&sandbox).await.unwrap();
    assert_eq!(
        fixture.sent(),
        [
            "find revocations",
            "find materials",
            "delete materials",
            "delete materials"
        ]
    );

    // A waiting revocation keeps every row.
    fixture.find("revocations", vec![doc! {"_id": "waiting"}]);
    fixture.find("materials", vec![supplied(1)]);
    assert!(custody(&remove(&sandbox).await));
    assert_eq!(fixture.sent(), ["find revocations"]);

    // A Sandbox with a managed credential reads nothing.
    assert!(custody(&remove(&retained_decisions::sandbox()).await));
    assert!(fixture.sent().is_empty());

    // The second row differs: the caller aborts its transaction.
    let mut foreign = supplied(2);
    foreign.insert("owner", "other");
    fixture.find("materials", vec![supplied(1), foreign]);
    assert!(custody(&remove(&sandbox).await));
    fixture.sent();

    // A row that somebody else removed first is no success.
    let gone = doc! {"ok": 1, "n": 0_i32};
    fixture.server.lock().unwrap().deletes.push_back(gone);
    fixture.find("materials", vec![supplied(1)]);
    assert!(superseded(&remove(&sandbox).await));
}

#[test]
fn a_supplied_credential_names_its_whole_row() {
    let sandbox = supplied_sandbox();
    let filter = |row: Document| {
        let row: Row = mongodb::bson::deserialize_from_document(row).unwrap();
        supplied_removal_filter(&sandbox, &stored(&row))
    };
    assert_eq!(
        filter(supplied(3)).unwrap(),
        doc! {
            "_id": "sbx_lifecycle:00000000000000000003", "owner": "owner",
            "sandbox_id": "sbx_lifecycle", "provider_key_id": format!("provided-{}", hash()),
            "generation": 3_i64, "source": {"kind": "provided", "key_sha256": hash()},
        }
    );
    for (field, value) in [
        ("_id", "sbx_lifecycle:00000000000000000004".into()),
        ("schema", 2_i64.into()),
        ("sandbox", "sbx_two".into()),
        ("owner", "other".into()),
        ("generation", mongodb::bson::Bson::Int64(0)),
        ("generation", mongodb::bson::Bson::Int64(-3)),
        ("source", doc! {"kind": "managed"}.into()),
        ("key", "provided-other".into()),
        ("version", 2_i64.into()),
        ("expires_at", "2027-02-01T00:00:00Z".into()),
    ] {
        let mut row = supplied(3);
        row.insert(field, value);
        assert!(custody(&filter(row)), "{field}");
    }
}

#[test]
fn a_waiting_revocation_keeps_supplied_credentials() {
    use SuppliedRemoval::{ReadRevocations, Refuse, Remove};
    assert_eq!(supplied_removal(false, None), ReadRevocations);
    assert_eq!(supplied_removal(false, Some(false)), Remove);
    assert_eq!(supplied_removal(false, Some(true)), Refuse);
    for revocation in [None, Some(false), Some(true)] {
        assert_eq!(supplied_removal(true, revocation), Refuse);
    }
}

#[test]
fn only_a_whole_supplied_row_is_removed() {
    const ROW: SuppliedRow<'_> = SuppliedRow {
        schema: 1,
        ids: ("row", "row"),
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        same_source: true,
        accepted: true,
    };
    assert!(supplied_row_matches(ROW));
    let changes: [fn(&mut SuppliedRow<'_>); 6] = [
        |row| row.schema = 2,
        |row| row.ids.0 = "other",
        |row| row.sandboxes.0 = "sbx_two",
        |row| row.owners.0 = "other",
        |row| row.same_source = false,
        |row| row.accepted = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut row = ROW;
        change(&mut row);
        assert!(!supplied_row_matches(row), "{place}");
    }
}

#[test]
fn a_debt_names_its_list_or_its_one_request() {
    use CarriedCredentials::{Listed, Migrated, Other};
    let older = |request, keys, unobserved| Migrated {
        request,
        keys,
        unobserved,
    };
    let fits = |_: &[&str]| Some(true);
    let list = ["one", "two"];
    assert_eq!(
        named_credentials(CredentialRevoke, Listed(&list), fits).unwrap(),
        list
    );
    let request = || older(Some(&"one"), 0, false);
    assert_eq!(
        named_credentials(CredentialRevoke, request(), fits).unwrap(),
        ["one"]
    );
    assert_eq!(
        named_credentials(CredentialRevoke, request(), |_| None).unwrap(),
        ["one"]
    );

    // A debt that does not say exactly which request it means names nothing.
    for unclear in [
        older(None, 0, false),
        older(Some(&"one"), 1, false),
        older(Some(&"one"), 0, true),
        Other,
    ] {
        assert!(named_credentials(CredentialRevoke, unclear, fits)
            .unwrap()
            .is_empty());
    }

    // The recorded authority is asked about exactly the carried credentials.
    let other = named_credentials(CredentialRevoke, Listed(&list), |asked| Some(asked != list));
    assert!(other.unwrap().is_empty());
    let other = named_credentials(CredentialRevoke, request(), |asked| Some(asked != ["one"]));
    assert!(other.unwrap().is_empty());
    for kind in [ChannelUnbind, HomeStorageRelease, PoolClaimCleanup] {
        assert!(custody(&named_credentials(kind, Listed(&list), fits)));
    }

    assert_eq!(
        debt_names(CredentialRevoke, DebtPayloadShape::Listed, Some(true)),
        DebtNames::Named
    );
    assert_eq!(
        debt_names(CredentialRevoke, DebtPayloadShape::Listed, Some(false)),
        DebtNames::Nothing
    );
    assert_eq!(
        debt_names(CredentialRevoke, DebtPayloadShape::Other, Some(true)),
        DebtNames::Nothing
    );
    assert_eq!(
        debt_names(ChannelUnbind, DebtPayloadShape::Other, Some(false)),
        DebtNames::Refused
    );
}

#[test]
fn a_named_credential_keeps_its_own_sealed_authority() {
    let key = CredentialTarget::Key {
        provider_identity: ISSUER.into(),
        provider_key_id: KEY.into(),
    };
    let mint = CredentialTarget::Mint {
        mint_op_id: "mint_93111111-1111-4111-8111-111111111111".into(),
        provider_identity: ISSUER.into(),
        request_digest: "1".repeat(64),
    };
    let mut authority = SealedCredentialAuthority::<RetirementAuthorityVersion> {
        owner_id: SubjectId("owner".into()),
        sandbox_id: SandboxId("sbx_lifecycle".into()),
        targets: vec![
            SealedCredentialTargetAuthority {
                target: mint.clone(),
                issuance: None,
                connection_ref: Some("foreign".into()),
                original_grant: None,
            },
            SealedCredentialTargetAuthority {
                target: key.clone(),
                issuance: Some(SealedCredentialIssuance {
                    mint_op_id: "stored-mint".into(),
                    request_digest: "stored-digest".into(),
                    generation: 9,
                }),
                connection_ref: Some("own".into()),
                original_grant: None,
            },
            SealedCredentialTargetAuthority {
                target: key.clone(),
                issuance: None,
                connection_ref: Some("later-match".into()),
                original_grant: None,
            },
        ],
    };
    let retired = retired_credential(&key, Some(&authority), known);
    assert!(matches!(
        retired.target,
        RetiredTarget::Key {
            issuer: ISSUER,
            valid: true
        }
    ));
    assert_eq!(retired.key, Some(KEY));
    assert_eq!(retired.connection_ref, Some("own"));
    let sealed = retired.sealed.unwrap();
    assert_eq!(
        (sealed.operation, sealed.digest, sealed.generation),
        ("stored-mint", "stored-digest", 9)
    );
    assert!(retired.grant.is_none());

    let bad = retired_credential(&key, Some(&authority), |_| false);
    assert!(matches!(
        bad.target,
        RetiredTarget::Key { valid: false, .. }
    ));
    let mint = retired_credential(&mint, Some(&authority), |_| panic!("mint has no key"));
    assert!(matches!(
        mint.target,
        RetiredTarget::Mint { issuer: ISSUER, .. }
    ));
    assert!(mint.key.is_none());
    assert!(mint.sealed.is_none());

    authority.targets.truncate(1);
    let retired = retired_credential(&key, Some(&authority), known);
    assert!(retired.sealed.is_none());
    assert!(retired.connection_ref.is_none());
    let absent = retired_credential(&key, None, known);
    assert!(absent.sealed.is_none());
    assert!(absent.connection_ref.is_none());
}

#[test]
fn all_sealed_target_coordinates_must_match() {
    let key = |issuer: &str, id: &str| CredentialTarget::Key {
        provider_identity: issuer.into(),
        provider_key_id: id.into(),
    };
    let mint = |operation: &str, issuer: &str, digest: &str| CredentialTarget::Mint {
        mint_op_id: operation.into(),
        provider_identity: issuer.into(),
        request_digest: digest.into(),
    };
    let expected_key = key("p", "key");
    assert!(retirement_target_equal(&expected_key, &key("p", "key")));
    assert!(!retirement_target_equal(&expected_key, &key("p", "other")));
    assert!(!retirement_target_equal(&expected_key, &key("q", "key")));
    let expected_mint = mint("operation", "p", "digest");
    assert!(retirement_target_equal(
        &expected_mint,
        &mint("operation", "p", "digest")
    ));
    assert!(!retirement_target_equal(
        &expected_mint,
        &mint("other", "p", "digest")
    ));
    assert!(!retirement_target_equal(
        &expected_mint,
        &mint("operation", "q", "digest")
    ));
    assert!(!retirement_target_equal(
        &expected_mint,
        &mint("operation", "p", "other")
    ));
    assert!(!retirement_target_equal(&expected_mint, &expected_key));
}
