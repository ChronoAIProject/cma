use super::played_server::{self, page, refused, take, Server};
use cma_core_store::credential_custody::{rules::*, *};
use cma_core_store::credential_issuance::CredentialCustodyError;
use cma_core_store::retired_credentials::identity::RevocationDocument;
use layer2_core::sandbox::{
    InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialAuthority,
    SandboxCredentialSource, ServiceConnectionSelection,
};
use layer2_core::{SandboxId, ServiceId, StoreError, SubjectId};
use layer3_adapter::GithubCredentialRoute;
use mongodb::bson::{doc, serialize_to_document, Document};
use mongodb::{Client, Collection};

const SANDBOX: &str = "sbx_one";
const SECRET: &str = "supplied-value";
const MATERIALS: &str = "sandbox_credentials";
const REVOCATIONS: &str = "sandbox_credential_revocations";

/// The digest of the one secret that the fixture knows.
fn digest_of(secret: &str) -> String {
    let fill = if secret == SECRET { "a" } else { "b" };
    fill.repeat(64)
}

/// Seals a secret by naming its row beside it.
#[derive(Clone, Copy)]
struct Cipher;

impl CredentialCipher for Cipher {
    type Sealed = String;
    type Secret = String;

    fn seal(&self, id: &str, secret: &String) -> Result<String, StoreError> {
        Ok(format!("{id}|{secret}"))
    }

    fn open(&self, id: &str, sealed: String) -> Result<String, StoreError> {
        match sealed.split_once('|') {
            Some((name, secret)) if name == id => Ok(secret.to_owned()),
            _ => Err(StoreError::Unavailable("no key".into())),
        }
    }

    fn digest(secret: &String) -> String {
        digest_of(secret)
    }

    fn valid_key(key: &str) -> bool {
        key.starts_with("provided-") || key == "nyxid_key"
    }
}

/// The owned parts of a credential.
#[derive(Clone)]
struct Credential {
    sandbox: SandboxId,
    owner: SubjectId,
    source: SandboxCredentialSource,
    authority: SandboxCredentialAuthority,
    route: Option<GithubCredentialRoute>,
    secret: String,
}

impl Credential {
    fn parts(&self) -> CredentialParts<'_, String> {
        CredentialParts {
            sandbox: &self.sandbox,
            owner: &self.owner,
            source: &self.source,
            authority: &self.authority,
            route: self.route.as_ref(),
            secret: &self.secret,
        }
    }

    fn sealed(&self) -> Result<CredentialRow<String>, StoreError> {
        seal(&Cipher, &self.parts())
    }

    fn row(&self) -> Document {
        serialize_to_document(&self.sealed().unwrap()).unwrap()
    }
}

fn supplied() -> Credential {
    let digest = digest_of(SECRET);
    Credential {
        sandbox: SandboxId(SANDBOX.into()),
        owner: SubjectId("owner".into()),
        authority: SandboxCredentialAuthority {
            generation: 3,
            provider_key_id: format!("provided-{digest}"),
            provider_state_version: 1,
            issued_at: "2027-01-01T00:00:00Z".into(),
            expires_at: String::new(),
            grant_fingerprint: "f".repeat(64),
        },
        source: SandboxCredentialSource::Provided { key_sha256: digest },
        route: None,
        secret: SECRET.into(),
    }
}

fn managed() -> Credential {
    let mut credential = supplied();
    credential.source = SandboxCredentialSource::Managed;
    credential.authority.provider_key_id = "nyxid_key".into();
    credential.authority.expires_at = "2027-02-01T00:00:00Z".into();
    credential
}

fn bound() -> Credential {
    let mut credential = supplied();
    credential.source = SandboxCredentialSource::Binding {
        binding_id: "binding".into(),
        tool_endpoint: None,
    };
    credential
}

fn malformed<T>(result: Result<T, StoreError>) -> String {
    match result {
        Err(StoreError::Malformed(text)) => text,
        Err(error) => panic!("another error: {error}"),
        Ok(_) => panic!("the credential was accepted"),
    }
}

const SHAPE: &str = "sandbox credential material has an unsupported shape";

#[test]
fn a_sealed_credential_opens_unchanged() {
    for credential in [supplied(), managed(), bound()] {
        let row = credential.sealed().unwrap();
        assert_eq!(row.id, "sbx_one:00000000000000000003");
        assert_eq!(row.value, format!("{}|{SECRET}", row.id));
        let opened = open(&Cipher, row).unwrap();
        assert_eq!(opened.sandbox, credential.sandbox);
        assert_eq!(opened.owner, credential.owner);
        assert_eq!(opened.source, credential.source);
        assert_eq!(opened.authority, credential.authority);
        assert!(opened.route.is_none());
        assert_eq!(opened.secret, SECRET);
    }
    // An old credential of the platform names no source, and a row never names an empty one.
    assert!(!managed().row().contains_key("source"));
    assert!(!managed().row().contains_key("github_route"));
    assert_eq!(
        managed().row().get_i64("document_schema_version").unwrap(),
        1
    );
}

#[test]
fn a_damaged_part_is_neither_sealed_nor_opened() {
    let changes: [fn(&mut Credential); 11] = [
        |credential| credential.sandbox = SandboxId(" ".into()),
        |credential| credential.owner = SubjectId(String::new()),
        |credential| credential.authority.generation = 0,
        |credential| credential.authority.provider_key_id = "provided-".into(),
        |credential| credential.authority.provider_key_id = "another_key".into(),
        |credential| credential.authority.provider_state_version = 0,
        |credential| credential.authority.issued_at = "yesterday".into(),
        |credential| credential.authority.expires_at = "2027-02-01T00:00:00Z".into(),
        |credential| credential.authority.grant_fingerprint = "F".repeat(64),
        |credential| credential.secret = "another-value".into(),
        |credential| {
            credential.source = SandboxCredentialSource::Provided {
                key_sha256: "b".repeat(64),
            }
        },
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut credential = supplied();
        change(&mut credential);
        assert_eq!(malformed(credential.sealed()), SHAPE, "{place}");
    }
    for expires_at in ["", "2027-01-01T00:00:00Z", "2026-12-31T23:59:59Z", "later"] {
        let mut credential = managed();
        credential.authority.expires_at = expires_at.into();
        assert_eq!(malformed(credential.sealed()), SHAPE, "{expires_at}");
    }
    // The name of the key of a binding must end with the digest of its secret.
    let mut credential = bound();
    credential.secret = "another-value".into();
    assert_eq!(malformed(credential.sealed()), SHAPE);

    // A stored credential is checked as a whole again after it was opened.
    let mut row = supplied().sealed().unwrap();
    row.owner.clear();
    assert_eq!(malformed(open(&Cipher, row)), SHAPE);
    let mut row = supplied().sealed().unwrap();
    row.value = format!("{}|another-value", row.id);
    assert_eq!(malformed(open(&Cipher, row)), SHAPE);

    let mut credential = supplied();
    credential.authority.generation = 1 << 63;
    let refusal = malformed(credential.sealed());
    assert_eq!(refusal, "credential generation is too large");
}

#[test]
fn a_stored_credential_is_opened_only_under_its_own_name() {
    use CustodyRow::{Renamed, Unsupported, Usable};
    assert_eq!(sealed_credential(1, 1, ("row", "row")), Usable);
    assert_eq!(sealed_credential(1, 1, ("row", "other")), Renamed);
    for (schema, generation) in [(2, 1), (0, 1), (1, 0), (1, -1)] {
        assert_eq!(
            sealed_credential(schema, generation, ("row", "row")),
            Unsupported
        );
        assert_eq!(
            sealed_credential(schema, generation, ("row", "other")),
            Unsupported
        );
    }

    // The cipher is not asked for a row that is refused.
    let changed = |change: fn(&mut CredentialRow<String>)| {
        let mut row = supplied().sealed().unwrap();
        row.value.clear();
        change(&mut row);
        malformed(open(&Cipher, row))
    };
    let form = "sandbox credential document has an unsupported shape";
    assert_eq!(changed(|row| row.document_schema_version = 2), form);
    assert_eq!(changed(|row| row.generation = 0), form);
    assert_eq!(changed(|row| row.generation = -3), form);
    let name = "sandbox credential id disagrees with its authority";
    assert_eq!(changed(|row| row.generation = 4), name);
    assert_eq!(changed(|row| row.sandbox_id = "sbx_two".into()), name);

    // A key that is not available is no damage.
    let mut row = supplied().sealed().unwrap();
    row.value.clear();
    let closed = open(&Cipher, row);
    assert!(matches!(closed, Err(StoreError::Unavailable(text)) if text == "no key"));
}

#[test]
fn a_supplied_secret_has_the_recorded_digest() {
    use RecordedSecret::{Digest, InKeyName, Issued};
    assert!(recorded_secret_matches(Issued, None));
    assert!(recorded_secret_matches(Digest("aa"), Some("aa")));
    assert!(recorded_secret_matches(
        InKeyName("provided-aa"),
        Some("aa")
    ));
    for (recorded, digest) in [
        (Digest("aa"), Some("bb")),
        (Digest("aa"), None),
        (InKeyName("provided-aa"), Some("bb")),
        (InKeyName("provided-aa"), None),
        (InKeyName("aa"), Some("aa")),
    ] {
        assert!(!recorded_secret_matches(recorded, digest), "{recorded:?}");
    }
}

#[test]
fn only_a_credential_of_the_platform_has_a_route() {
    assert!(credential_fits_source(true, false, None, true));
    assert!(credential_fits_source(true, true, Some(true), true));
    assert!(!credential_fits_source(true, false, Some(true), true));
    assert!(!credential_fits_source(true, true, Some(false), true));
    assert!(!credential_fits_source(false, true, None, true));
    assert!(!credential_fits_source(true, false, None, false));

    // No digest is taken of a secret that the platform issued.
    let issued = managed();
    let untaken = || panic!("no digest is recorded");
    assert!(matches_source(
        &issued.source,
        &issued.authority,
        None,
        untaken
    ));
    let route = GithubCredentialRoute {
        service_id: "github".into(),
        catalog_id: "catalog".into(),
        other_services: vec![],
        repository_scope: None,
    };
    let fits = |credential: &Credential| {
        let digest = || digest_of(&credential.secret);
        matches_source(
            &credential.source,
            &credential.authority,
            Some(&route),
            digest,
        )
    };
    assert!(fits(&issued));
    assert!(!fits(&supplied()));
}

#[test]
fn each_source_uses_its_own_digest_evidence() {
    let mut connected = managed();
    connected.source = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: ServiceId::new("github"),
                connection_id: "connection".into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "owner/repository".into(),
        },
    };
    for credential in [managed(), connected] {
        assert!(matches_source(&credential.source, &credential.authority, None, || {
            panic!("a managed credential must never ask for a digest")
        }));
    }
    for credential in [supplied(), bound()] {
        for (digest, expected) in [("a".repeat(64), true), ("b".repeat(64), false)] {
            let mut called = false;
            let accepted = matches_source(&credential.source, &credential.authority, None, || {
                called = true;
                digest
            });
            assert!(called);
            assert_eq!(accepted, expected);
        }
    }
}

#[test]
fn a_credential_is_used_only_when_each_part_is_valid() {
    let hex = [b'f'; 64];
    let whole = CustodyCredential {
        sandbox: SANDBOX,
        owner: "owner",
        generation: 1,
        key_valid: true,
        state_version: 1,
        fits_source: true,
        managed: true,
        issued: Some(5),
        expires: Some(6),
        fingerprint: &hex,
    };
    assert!(credential_usable(whole));
    let changes: [fn(&mut CustodyCredential<'_>); 11] = [
        |credential| credential.sandbox = " \t",
        |credential| credential.owner = "",
        |credential| credential.generation = 0,
        |credential| credential.key_valid = false,
        |credential| credential.state_version = 0,
        |credential| credential.fits_source = false,
        |credential| credential.issued = None,
        |credential| credential.expires = None,
        |credential| credential.expires = Some(5),
        |credential| credential.fingerprint = &[b'f'; 63],
        |credential| credential.fingerprint = &[b'F'; 64],
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut credential = whole;
        change(&mut credential);
        assert!(!credential_usable(credential), "{place}");
    }
    // A supplied credential may have no end, but it always has a beginning.
    let mut endless = whole;
    (endless.managed, endless.expires) = (false, None);
    assert!(credential_usable(endless));
    endless.issued = None;
    assert!(!credential_usable(endless));
}

#[test]
fn a_generation_is_stored_only_as_a_signed_number() {
    assert_eq!(signed_generation(0), Some(0));
    assert_eq!(signed_generation(i64::MAX as u64), Some(i64::MAX));
    assert_eq!(signed_generation(i64::MAX as u64 + 1), None);
}

fn revocation() -> RevocationDocument {
    RevocationDocument {
        id: "sbx_one:nyxid_key".into(),
        document_schema_version: 1,
        sandbox_id: SANDBOX.into(),
        owner: "owner".into(),
        provider_key_id: "nyxid_key".into(),
    }
}

#[test]
fn a_waiting_revocation_names_a_valid_key() {
    let read = |row| read_revocation(row, Cipher::valid_key);
    let waiting = read(revocation()).unwrap();
    assert_eq!(
        waiting,
        CredentialRevocation {
            sandbox_id: SandboxId(SANDBOX.into()),
            owner: SubjectId("owner".into()),
            provider_key_id: "nyxid_key".into(),
        }
    );
    let changed = |change: fn(&mut RevocationDocument)| {
        let mut row = revocation();
        change(&mut row);
        malformed(read(row))
    };
    let form = "sandbox credential revocation has an unsupported shape";
    assert_eq!(changed(|row| row.document_schema_version = 2), form);
    assert_eq!(changed(|row| row.sandbox_id = " ".into()), form);
    assert_eq!(changed(|row| row.owner.clear()), form);
    assert_eq!(changed(|row| row.provider_key_id = "another".into()), form);
    let name = "sandbox credential revocation id disagrees with its authority";
    assert_eq!(changed(|row| row.id = "sbx_two:nyxid_key".into()), name);
}

#[test]
fn a_store_error_keeps_its_retryability() {
    assert!(matches!(
        custody_error(StoreError::Unavailable("offline".into())),
        CredentialCustodyError::Unavailable(text) if text == "offline"
    ));
    assert!(matches!(
        custody_error(StoreError::Malformed("bad row".into())),
        CredentialCustodyError::Corrupt(text) if text.contains("bad row")
    ));
    assert!(matches!(
        custody_error(StoreError::ReferenceUnavailable("absent".into())),
        CredentialCustodyError::Corrupt(text) if text == "requested reference unavailable: absent"
    ));
    assert!(matches!(
        custody_error(StoreError::RevisionConflict { expected: 3, actual: 4 }),
        CredentialCustodyError::Corrupt(text) if text == "stored revision changed: expected 3, found 4"
    ));
}

struct Fixture {
    client: Client,
    server: Server,
    credentials: Collection<CredentialRow<String>>,
    revocations: Collection<RevocationDocument>,
}

impl Fixture {
    async fn new() -> Self {
        let (client, server) = played_server::start().await;
        let database = client.database(played_server::DATABASE);
        Self {
            credentials: database.collection(MATERIALS),
            revocations: database.collection(REVOCATIONS),
            client,
            server,
        }
    }

    fn custody(&self) -> CredentialCustody<'_, Cipher> {
        CredentialCustody {
            credentials: &self.credentials,
            revocations: &self.revocations,
            cipher: Cipher,
        }
    }

    fn find(&self, collection: &'static str, answer: Document) {
        self.server.lock().unwrap().find(collection, answer);
    }

    fn sent(&self) -> Vec<Document> {
        take(&self.server)
    }
}

#[test]
fn a_credential_of_the_platform_is_not_inserted_directly() {
    assert!(direct_custody_admitted(false));
    assert!(!direct_custody_admitted(true));
}

#[tokio::test]
async fn a_supplied_credential_is_kept_once_for_its_generation() {
    let fixture = Fixture::new().await;
    let custody = fixture.custody();
    let refusal = custody.insert(&managed().parts()).await;
    assert!(matches!(
        refusal,
        Err(CredentialCustodyError::Unavailable(_))
    ));
    let mut damaged = supplied();
    damaged.authority.generation = 0;
    let refusal = custody.insert(&damaged.parts()).await;
    assert!(matches!(refusal, Err(CredentialCustodyError::Corrupt(_))));
    assert!(fixture.sent().is_empty());

    custody.insert(&supplied().parts()).await.unwrap();
    let sent = fixture.sent();
    let [insert] = sent.as_slice() else {
        panic!("one insert: {sent:?}")
    };
    assert_eq!(
        insert.get_array("documents").unwrap(),
        &[supplied().row().into()]
    );

    let used = doc! {"ok": 1, "n": 0, "writeErrors": [
        {"index": 0, "code": 11_000, "errmsg": "E11000 duplicate key"}
    ]};
    for (answer, duplicate) in [(used, true), (refused(), false)] {
        fixture.server.lock().unwrap().inserts.push_back(answer);
        let refusal = custody.insert(&supplied().parts()).await.unwrap_err();
        let kept = matches!(refusal, CredentialCustodyError::Duplicate);
        assert_eq!(kept, duplicate, "{refusal}");
    }
}

#[tokio::test]
async fn stored_credentials_are_read_by_generation() {
    let fixture = Fixture::new().await;
    let custody = fixture.custody();
    let sandbox = SandboxId(SANDBOX.into());
    let mut next = managed();
    next.authority.generation = 4;
    let mut damaged = supplied().row();
    damaged.insert("owner", "");

    fixture.find(MATERIALS, page(vec![supplied().row()]));
    let read = custody.read(&sandbox, 3).await.unwrap().unwrap();
    assert_eq!(read.secret, SECRET);
    let asked = fixture.sent();
    assert_eq!(
        asked[0].get_document("filter").unwrap(),
        &doc! {"_id": "sbx_one:00000000000000000003"}
    );
    fixture.find(MATERIALS, page(vec![]));
    assert!(custody.read(&sandbox, 3).await.unwrap().is_none());
    fixture.find(MATERIALS, page(vec![damaged.clone()]));
    let refusal = custody.read(&sandbox, 3).await.err();
    assert!(matches!(refusal, Some(CredentialCustodyError::Corrupt(_))));
    fixture.find(MATERIALS, refused());
    let refusal = custody.read(&sandbox, 3).await.err();
    assert!(matches!(
        refusal,
        Some(CredentialCustodyError::Unavailable(_))
    ));

    // Inside a transaction the error of the row stays as it is.
    let mut session = fixture.client.start_session().await.unwrap();
    fixture.find(MATERIALS, page(vec![supplied().row()]));
    let read = custody.read_in_session(&sandbox, 3, &mut session).await;
    assert_eq!(read.unwrap().unwrap().authority, supplied().authority);
    fixture.find(MATERIALS, page(vec![damaged.clone()]));
    let refusal = custody.read_in_session(&sandbox, 3, &mut session).await;
    assert_eq!(malformed(refusal), SHAPE);
    fixture.find(MATERIALS, refused());
    let refusal = custody.read_in_session(&sandbox, 3, &mut session).await;
    assert!(matches!(refusal, Err(StoreError::Unavailable(_))));

    fixture.sent();
    fixture.find(MATERIALS, page(vec![supplied().row(), next.row()]));
    let list = custody.list(&sandbox).await.unwrap();
    let generations: Vec<_> = list.iter().map(|one| one.authority.generation).collect();
    assert_eq!(generations, [3, 4]);
    let asked = fixture.sent();
    assert_eq!(
        asked[0].get_document("sort").unwrap(),
        &doc! {"generation": 1}
    );
    fixture.find(MATERIALS, page(vec![next.row(), damaged]));
    let refusal = custody.list(&sandbox).await.err();
    assert!(matches!(refusal, Some(CredentialCustodyError::Corrupt(_))));
}

#[tokio::test]
async fn waiting_revocations_are_read_as_a_whole() {
    let fixture = Fixture::new().await;
    let custody = fixture.custody();
    let sandbox = SandboxId(SANDBOX.into());
    let row = serialize_to_document(&revocation()).unwrap();
    let mut damaged = row.clone();
    damaged.insert("_id", "sbx_two:nyxid_key");

    fixture.find(REVOCATIONS, page(vec![row.clone()]));
    let waiting = custody.waiting_revocations(&sandbox).await.unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].provider_key_id, "nyxid_key");
    let asked = fixture.sent();
    assert_eq!(
        asked[0].get_document("filter").unwrap(),
        &doc! {"sandbox_id": SANDBOX}
    );
    fixture.find(REVOCATIONS, page(vec![row, damaged]));
    let refusal = custody.waiting_revocations(&sandbox).await;
    assert!(matches!(refusal, Err(CredentialCustodyError::Corrupt(_))));
    fixture.find(REVOCATIONS, refused());
    let refusal = custody.waiting_revocations(&sandbox).await;
    assert!(matches!(
        refusal,
        Err(CredentialCustodyError::Unavailable(_))
    ));
}

#[test]
fn credential_indexes_allow_one_row_for_each_generation() {
    let [unique] = credential_indexes();
    assert_eq!(unique.keys, doc! {"sandbox_id": 1, "generation": 1});
    let options = unique.options.unwrap();
    assert_eq!(options.unique, Some(true));
    assert_eq!(
        options.name.as_deref(),
        Some("sandbox_credentials_generation")
    );
    let [waiting] = revocation_indexes();
    assert_eq!(waiting.keys, doc! {"sandbox_id": 1});
    let options = waiting.options.unwrap();
    assert_eq!(options.unique, None);
    assert_eq!(
        options.name.as_deref(),
        Some("sandbox_credential_revocations_sandbox")
    );
}
