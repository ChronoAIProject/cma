//! Supplied credentials of a binding. The rows are the real ones of Core Store; the vault is a fixture
//! that counts every call, and its opened type can be neither copied, printed nor stored.

use super::played_server::{self, page, refused, take, Server};
use super::retained_decisions;
use cma_core_store::binding_credentials::{rules::*, *};
use cma_core_store::credential_custody::{
    self, CredentialCipher, CredentialParts, CredentialRow, OpenedCredential,
};
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority, SandboxCredentialSource};
use layer2_core::{SandboxId, StoreError, SubjectId};
use mongodb::bson::{doc, serialize_to_bson, serialize_to_document, Bson, Document};
use mongodb::{Client, Collection};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) const SECRET: &str = "q7Zk2vXw9Rt4Lm8P";
pub(super) const OTHER: &str = "another-value";
pub(super) const ROWS: &str = "materials";
const NAME: &str = "sbx_lifecycle:00000000000000000003";

/// A secret that can be neither printed, copied nor stored, so Core Store needs none of these.
pub(super) struct Hidden(String);

type Opened = OpenedCredential<Hidden>;
type Change = fn(&mut Opened);

struct Cipher;

fn backwards(text: &str) -> String {
    text.chars().rev().collect()
}

impl CredentialCipher for Cipher {
    type Sealed = String;
    type Secret = Hidden;

    fn seal(&self, id: &str, secret: &Hidden) -> Result<String, StoreError> {
        Ok(format!("{id}|{}", backwards(&secret.0)))
    }

    fn open(&self, id: &str, sealed: String) -> Result<Hidden, StoreError> {
        match sealed.split_once('|') {
            Some((name, secret)) if name == id => Ok(Hidden(backwards(secret))),
            _ => Err(StoreError::Unavailable("no key".into())),
        }
    }

    fn digest(secret: &Hidden) -> String {
        let fill = if secret.0 == SECRET { "a" } else { "b" };
        fill.repeat(64)
    }

    fn valid_key(key: &str) -> bool {
        key.starts_with("provided-")
    }
}

/// How often the vault was asked to open and to seal.
#[derive(Default)]
pub(super) struct Calls {
    opened: AtomicUsize,
    sealed: AtomicUsize,
}

pub(super) struct Vault<'a>(&'a Calls);

fn parts(credential: &Opened) -> CredentialParts<'_, Hidden> {
    CredentialParts {
        sandbox: &credential.sandbox,
        owner: &credential.owner,
        source: &credential.source,
        authority: &credential.authority,
        route: credential.route.as_ref(),
        secret: &credential.secret,
    }
}

impl SuppliedVault for Vault<'_> {
    type Sealed = String;
    type Opened = Opened;

    fn usable(credential: &Opened) -> bool {
        credential_custody::require_usable::<Cipher>(&parts(credential)).is_ok()
    }

    fn seal(&self, credential: &Opened) -> Option<CredentialRow<String>> {
        self.0.sealed.fetch_add(1, Ordering::Relaxed);
        credential_custody::seal(&Cipher, &parts(credential)).ok()
    }

    fn open(&self, row: CredentialRow<String>) -> Option<Opened> {
        self.0.opened.fetch_add(1, Ordering::Relaxed);
        credential_custody::open(&Cipher, row).ok()
    }

    fn view(credential: &Opened) -> SuppliedView<'_> {
        SuppliedView {
            sandbox: &credential.sandbox,
            owner: &credential.owner,
            source: &credential.source,
            authority: &credential.authority,
        }
    }

    fn same_secret(left: &Opened, right: &Opened) -> bool {
        left.secret.0 == right.secret.0
    }
}

pub(super) fn credential(secret: &str) -> Opened {
    let secret = Hidden(secret.into());
    OpenedCredential {
        sandbox: SandboxId("sbx_lifecycle".into()),
        owner: SubjectId("owner".into()),
        source: SandboxCredentialSource::Binding {
            binding_id: "binding".into(),
            tool_endpoint: None,
        },
        authority: SandboxCredentialAuthority {
            generation: 3,
            provider_key_id: format!("provided-{}", Cipher::digest(&secret)),
            provider_state_version: 1,
            issued_at: "2027-01-01T00:00:00Z".into(),
            expires_at: String::new(),
            grant_fingerprint: "f".repeat(64),
        },
        route: None,
        secret,
    }
}

/// The stored row of a credential after a change. It stands under its own name.
fn sealed(secret: &str, change: Change) -> Document {
    let mut credential = credential(secret);
    change(&mut credential);
    let row = credential_custody::seal(&Cipher, &parts(&credential));
    serialize_to_document(&row.ok().unwrap()).unwrap()
}

pub(super) fn row(secret: &str) -> Document {
    sealed(secret, |_| {})
}

/// The stored row after one of its fields was changed by hand.
pub(super) fn changed(field: &str, value: impl Into<Bson>) -> Document {
    let mut row = row(SECRET);
    assert!(row.insert(field, value).is_some(), "{field} is stored");
    row
}

/// Rows of another credential. `true` marks the ones that a removal refuses too.
fn foreign() -> Vec<(&'static str, bool, Document)> {
    let managed = serialize_to_bson(&SandboxCredentialSource::Managed).unwrap();
    let print: Change = |own| own.authority.grant_fingerprint = "0".repeat(64);
    vec![
        (
            "sandbox",
            true,
            sealed(SECRET, |own| own.sandbox = SandboxId("sbx_two".into())),
        ),
        (
            "owner",
            true,
            sealed(SECRET, |own| own.owner = SubjectId("other".into())),
        ),
        ("source", true, changed("source", managed)),
        (
            "generation",
            false,
            sealed(SECRET, |own| own.authority.generation = 4),
        ),
        ("fingerprint", false, sealed(SECRET, print)),
        // Rows of another form, or not under their own name.
        ("form", true, changed("document_schema_version", 2_i64)),
        ("name", true, changed("_id", "sbx_lifecycle:4")),
        ("moved", true, changed("generation", 4_i64)),
        ("negative", true, changed("generation", -3_i64)),
    ]
}

pub(super) fn bound() -> Sandbox {
    let mut sandbox = retained_decisions::sandbox();
    sandbox.credential.source = credential(SECRET).source;
    sandbox.credential.current = Some(credential(SECRET).authority);
    sandbox
}

pub(super) struct Fixture {
    pub client: Client,
    pub server: Server,
    materials: Collection<CredentialRow<String>>,
    calls: Calls,
}

impl Fixture {
    pub(super) async fn new() -> Self {
        let (client, server) = played_server::start().await;
        let database = client.database(played_server::DATABASE);
        Self {
            materials: database.collection(ROWS),
            calls: Calls::default(),
            client,
            server,
        }
    }

    pub(super) fn rows<'a>(&'a self, database: &'a str) -> BindingCredentials<'a, Vault<'a>> {
        BindingCredentials {
            materials: &self.materials,
            vault: Vault(&self.calls),
            database,
        }
    }

    pub(super) fn find(&self, rows: Vec<Document>) {
        self.server.lock().unwrap().find(ROWS, page(rows));
    }

    /// How often a row was opened since the last call.
    pub(super) fn opened(&self) -> usize {
        self.calls.opened.swap(0, Ordering::Relaxed)
    }

    /// How often a credential was sealed since the last call.
    fn sealed(&self) -> usize {
        self.calls.sealed.swap(0, Ordering::Relaxed)
    }

    fn sent(&self) -> Vec<String> {
        played_server::sent(&self.server)
    }
}

fn conflicts<T>(result: &Result<T, BindingCredentialError>) -> bool {
    matches!(result, Err(BindingCredentialError::Conflict))
}

#[tokio::test]
async fn a_sandbox_opens_the_credential_that_it_records() {
    let fixture = Fixture::new().await;
    let mut session = fixture.client.start_session().await.unwrap();
    let rows = fixture.rows(played_server::DATABASE);
    let (sandbox, known) = (bound(), credential(SECRET));

    fixture.find(vec![row(SECRET)]);
    let opened = rows.current(&mut session, &sandbox).await.ok().unwrap();
    assert!(opened.secret.0 == SECRET);
    assert_eq!(opened.sandbox, known.sandbox);
    assert_eq!(opened.owner, known.owner);
    assert_eq!(opened.source, known.source);
    assert_eq!(opened.authority, known.authority);
    assert_eq!(fixture.opened(), 1);
    let sent = take(&fixture.server);
    assert_eq!(sent[0].get_document("filter").unwrap(), &doc! {"_id": NAME});

    assert!(conflicts(&rows.current(&mut session, &sandbox).await));
    fixture.find(vec![changed("value", "another-name|sealed")]);
    assert!(conflicts(&rows.current(&mut session, &sandbox).await));
    assert_eq!(fixture.opened(), 1, "only the vault finds a damaged secret");
    fixture.server.lock().unwrap().find(ROWS, refused());
    assert!(matches!(
        rows.current(&mut session, &sandbox).await,
        Err(BindingCredentialError::Mongo(_))
    ));
    fixture.sent();

    // Another database and a Sandbox without a recorded credential read nothing.
    let elsewhere = fixture.rows("elsewhere");
    assert!(conflicts(&elsewhere.current(&mut session, &sandbox).await));
    let empty = retained_decisions::sandbox();
    assert!(empty.credential.current.is_none());
    assert!(conflicts(&rows.current(&mut session, &empty).await));
    assert!(fixture.sent().is_empty());
}

#[tokio::test]
async fn a_row_is_opened_only_with_the_recorded_authority() {
    let fixture = Fixture::new().await;
    let mut session = fixture.client.start_session().await.unwrap();
    let rows = fixture.rows(played_server::DATABASE);
    let refuses = [
        (
            "key",
            changed("provider_key_id", format!("provided-{}", "b".repeat(64))),
        ),
        ("version", changed("provider_state_version", 2_i64)),
        ("start", changed("issued_at", "2027-01-02T00:00:00Z")),
        ("end", changed("expires_at", "2027-02-01T00:00:00Z")),
    ];
    let foreign = foreign().into_iter().map(|(name, _, row)| (name, row));
    for (name, stored) in foreign.chain(refuses) {
        fixture.find(vec![stored]);
        let answer = rows.current(&mut session, &bound()).await;
        assert!(conflicts(&answer), "{name}");
        assert_eq!(fixture.opened(), 0, "{name}");
    }
}

#[tokio::test]
async fn a_supplied_credential_is_kept_once() {
    let fixture = Fixture::new().await;
    let mut session = fixture.client.start_session().await.unwrap();
    let rows = fixture.rows(played_server::DATABASE);
    let known = credential(SECRET);

    rows.retain(&mut session, &known).await.unwrap();
    let sent = take(&fixture.server);
    let [read, inserted] = sent.as_slice() else {
        panic!("one read and one insert: {sent:?}")
    };
    assert_eq!(read.get_document("filter").unwrap(), &doc! {"_id": NAME});
    let inserted = inserted.get_array("documents").unwrap();
    assert_eq!(inserted, &[Bson::Document(row(SECRET))]);
    assert_eq!((fixture.sealed(), fixture.opened()), (1, 0));

    // A repeated write finds the same credential, also with another time of its first write.
    for stored in [row(SECRET), changed("issued_at", "2027-01-02T00:00:00Z")] {
        fixture.find(vec![stored]);
        rows.retain(&mut session, &known).await.unwrap();
        assert_eq!(fixture.sent(), ["find materials"]);
        assert_eq!((fixture.sealed(), fixture.opened()), (0, 1));
    }

    let damaged = changed("value", "another-name|sealed");
    for (name, stored) in [("secret", row(OTHER)), ("damaged", damaged)] {
        fixture.find(vec![stored]);
        let answer = rows.retain(&mut session, &known).await;
        assert!(conflicts(&answer), "{name}");
        assert_eq!(fixture.sent(), ["find materials"]);
        assert_eq!((fixture.sealed(), fixture.opened()), (0, 1), "{name}");
    }

    // A managed, an incomplete and a foreign credential reach no database.
    let mut managed = credential(SECRET);
    managed.source = SandboxCredentialSource::Managed;
    assert!(conflicts(&rows.retain(&mut session, &managed).await));
    let mut incomplete = credential(SECRET);
    incomplete.authority.provider_state_version = 0;
    assert!(conflicts(&rows.retain(&mut session, &incomplete).await));
    let elsewhere = fixture.rows("elsewhere");
    let answer = elsewhere.retain(&mut session, &known).await;
    assert!(conflicts(&answer));
    assert!(fixture.sent().is_empty());
    assert_eq!((fixture.sealed(), fixture.opened()), (0, 0));
}

#[tokio::test]
async fn a_repeated_write_opens_only_the_row_of_the_same_credential() {
    let fixture = Fixture::new().await;
    let mut session = fixture.client.start_session().await.unwrap();
    let rows = fixture.rows(played_server::DATABASE);
    for (name, _, stored) in foreign() {
        fixture.find(vec![stored]);
        let answer = rows.retain(&mut session, &credential(SECRET)).await;
        assert!(conflicts(&answer), "{name}");
        assert_eq!(fixture.sent(), ["find materials"], "{name}");
        assert_eq!((fixture.sealed(), fixture.opened()), (0, 0), "{name}");
    }
}

#[tokio::test]
async fn every_credential_is_checked_before_all_are_removed() {
    let fixture = Fixture::new().await;
    let mut session = fixture.client.start_session().await.unwrap();
    let rows = fixture.rows(played_server::DATABASE);
    let known = credential(SECRET);
    let (sandbox, owner) = (&known.sandbox, &known.owner);

    let next = sealed(SECRET, |own| own.authority.generation = 4);
    fixture.find(vec![row(SECRET), next]);
    rows.forget(&mut session, sandbox, owner).await.unwrap();
    let sent = take(&fixture.server);
    let [read, removed] = sent.as_slice() else {
        panic!("one read and one removal: {sent:?}")
    };
    let place = doc! {"sandbox_id": "sbx_lifecycle"};
    assert_eq!(read.get_document("filter").unwrap(), &place);
    let removals: Vec<&Document> = removed
        .get_array("deletes")
        .unwrap()
        .iter()
        .map(|removal| removal.as_document().unwrap())
        .collect();
    let [removal] = removals.as_slice() else {
        panic!("one removal: {removals:?}")
    };
    assert_eq!(removal.get_document("q").unwrap(), &place);
    assert_eq!(removal.get_i32("limit").ok(), Some(0));

    for (name, refuses, stored) in foreign() {
        if !refuses {
            continue;
        }
        fixture.find(vec![row(SECRET), stored]);
        let answer = rows.forget(&mut session, sandbox, owner).await;
        assert!(conflicts(&answer), "{name}");
        assert_eq!(fixture.sent(), ["find materials"], "{name}");
    }
    let elsewhere = fixture.rows("elsewhere");
    let answer = elsewhere.forget(&mut session, sandbox, owner).await;
    assert!(conflicts(&answer));
    assert!(fixture.sent().is_empty());
    assert_eq!(fixture.opened(), 0, "a removal opens no secret");
}

#[tokio::test]
async fn a_removal_waits_for_the_end_of_the_scan() {
    let fixture = Fixture::new().await;
    let mut session = fixture.client.start_session().await.unwrap();
    let rows = fixture.rows(played_server::DATABASE);
    let known = credential(SECRET);
    let managed = serialize_to_bson(&SandboxCredentialSource::Managed).unwrap();

    // A later good row does not repair an earlier refusal.
    fixture.find(vec![changed("source", managed), row(SECRET)]);
    let answer = rows
        .forget(&mut session, &known.sandbox, &known.owner)
        .await;
    assert!(conflicts(&answer));
    assert_eq!(fixture.sent(), ["find materials"]);

    // After a good row, neither an unreadable row nor a failed read lets the removal go on.
    let unreadable = changed("generation", "three");
    fixture.find(vec![row(SECRET), unreadable]);
    let answer = rows
        .forget(&mut session, &known.sandbox, &known.owner)
        .await;
    assert!(matches!(answer, Err(BindingCredentialError::Mongo(_))));
    assert_eq!(fixture.sent(), ["find materials"]);
    let mut first = page(vec![row(SECRET)]);
    let cursor = first.get_document_mut("cursor").unwrap();
    cursor.insert("id", 7_i64);
    fixture.server.lock().unwrap().find(ROWS, first);
    let answer = rows
        .forget(&mut session, &known.sandbox, &known.owner)
        .await;
    assert!(matches!(answer, Err(BindingCredentialError::Mongo(_))));
    let sent = fixture.sent();
    assert_eq!(&sent[..2], ["find materials", "getMore"]);
    assert!(sent.iter().all(|name| !name.starts_with("delete")));

    // Without a row, there is nothing that forbids the removal.
    rows.forget(&mut session, &known.sandbox, &known.owner)
        .await
        .unwrap();
    // The driver closes the cursor of the failed read whenever it likes.
    let mut sent = fixture.sent();
    sent.retain(|name| !name.starts_with("killCursors"));
    assert_eq!(sent, ["find materials", "delete materials"]);
    assert_eq!(fixture.opened(), 0);
}

#[tokio::test]
async fn a_credential_with_a_damaged_secret_is_removed_unopened() {
    let fixture = Fixture::new().await;
    let mut session = fixture.client.start_session().await.unwrap();
    let rows = fixture.rows(played_server::DATABASE);
    let known = credential(SECRET);
    fixture.find(vec![row(SECRET), changed("value", "another-name|sealed")]);
    rows.forget(&mut session, &known.sandbox, &known.owner)
        .await
        .unwrap();
    assert_eq!(fixture.sent(), ["find materials", "delete materials"]);
    assert_eq!(fixture.opened(), 0);
}

#[test]
fn a_binding_reaches_supplied_credentials_of_its_database() {
    assert!(binding_custody_admitted(("one", "one"), false));
    assert!(!binding_custody_admitted(("one", "two"), false));
    assert!(!binding_custody_admitted(("one", "one"), true));
}

#[test]
fn a_sandbox_uses_exactly_its_recorded_credential() {
    const OWN: UsedCredential<'_> = UsedCredential {
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        same_source: true,
        same_authority: true,
    };
    assert!(credential_used(OWN));
    let changes: [fn(&mut UsedCredential<'_>); 4] = [
        |own| own.sandboxes.0 = "sbx_two",
        |own| own.owners.0 = "other",
        |own| own.same_source = false,
        |own| own.same_authority = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut own = OWN;
        change(&mut own);
        assert!(!credential_used(own), "{place}");
    }
}

#[test]
fn a_repeated_write_keeps_only_the_same_credential() {
    const SAME: RetainedCredential<'_> = RetainedCredential {
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        fingerprints: ("print", "print"),
        same_source: true,
        same_secret: true,
    };
    assert!(credential_retained(SAME));
    let changes: [fn(&mut RetainedCredential<'_>); 5] = [
        |same| same.sandboxes.0 = "sbx_two",
        |same| same.owners.0 = "other",
        |same| same.fingerprints.0 = "other",
        |same| same.same_source = false,
        |same| same.same_secret = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut same = SAME;
        change(&mut same);
        assert!(!credential_retained(same), "{place}");
    }
}

#[test]
fn a_binding_removes_only_its_own_supplied_credentials() {
    let (one, two) = (("one", "one"), ("two", "one"));
    assert!(credential_forgotten(one, one, false));
    assert!(!credential_forgotten(two, one, false));
    assert!(!credential_forgotten(one, two, false));
    assert!(!credential_forgotten(one, one, true));
}

#[test]
fn a_secret_is_compared_only_behind_the_same_row() {
    const SAME: ComparableCredential<'_> = ComparableCredential {
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        generations: (3, 3),
        fingerprints: ("print", "print"),
        same_source: true,
    };
    assert!(credential_comparable(SAME));
    let changes: [fn(&mut ComparableCredential<'_>); 5] = [
        |same| same.sandboxes.0 = "sbx_two",
        |same| same.owners.0 = "other",
        |same| same.generations.0 = 4,
        |same| same.fingerprints.0 = "other",
        |same| same.same_source = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut same = SAME;
        change(&mut same);
        assert!(!credential_comparable(same), "{place}");
    }
}

#[test]
fn every_stored_row_decides_about_the_removal() {
    const GOOD: ForgottenRow<'_> = ForgottenRow {
        named: true,
        sandboxes: ("sbx_one", "sbx_one"),
        owners: ("owner", "owner"),
        managed: false,
    };
    let changes: [fn(&mut ForgottenRow<'_>); 4] = [
        |row| row.named = false,
        |row| row.sandboxes.0 = "sbx_two",
        |row| row.owners.0 = "other",
        |row| row.managed = true,
    ];
    for rows in [&[][..], &[GOOD], &[GOOD, GOOD]] {
        assert!(credentials_forgotten(rows, true));
        assert!(!credentials_forgotten(rows, false));
    }
    for (place, change) in changes.into_iter().enumerate() {
        let mut bad = GOOD;
        change(&mut bad);
        for rows in [[bad, GOOD, GOOD], [GOOD, bad, GOOD], [GOOD, GOOD, bad]] {
            assert!(!credentials_forgotten(&rows, true), "{place}");
        }
    }
}
