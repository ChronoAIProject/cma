use cma_platform::profiles::ProfileStoreError;

use super as retained_reader;
use mongodb::bson::{doc, DateTime, Document};

const STAMP: &str = "2026-11-14T00:00:00Z";

fn row(kind: &str) -> Document {
    doc! {
        "_id": "profile-a",
        "document_schema_version": 7_i64,
        "owner": "deleted-account",
        "name": "",
        "description": "",
        "visibility": "private",
        "kind": kind,
        "retired_at": STAMP,
        "account_erasure_retained": true,
        "account_erasure_fenced": true,
        "account_erasure_fenced_at": DateTime::from_millis(0),
        "record": {
            "id": "profile-a",
            "owner": "deleted-account",
            "name": "",
            "description": "",
            "visibility": "private",
            "retired_at": STAMP,
            "availability": { "always_keep_alive": true },
        },
    }
}

fn require_version(row: &Document) -> Result<(), String> {
    if row.get_i64("document_schema_version").ok() == Some(7) {
        Ok(())
    } else {
        Err("validator refused schema".into())
    }
}

#[test]
fn retained_profile_hydrates_the_exact_inert_draft_for_each_fenced_kind() {
    for (kind, draft) in [
        (
            "agent",
            doc! {
                "thinking_effort": "minimal", "permission_level": "guarded",
                "skills": [], "system_prompt": "",
            },
        ),
        (
            "workspace",
            doc! {
                "location": { "type": "directory", "name": "deleted-profile" },
                "name": "deleted-profile", "setup_commands": [], "agent_profiles": [],
            },
        ),
        (
            "sandbox",
            doc! {
                "cpu_millis": 0_i64, "memory_mib": 0_i64, "nyxid_services": [],
                "agent_provider": "codex", "model_access": "chronoai_managed",
                "max_workspaces": 0_i32, "max_agents_per_workspace": 0_i32,
                "workspace_profiles": [], "software_install_commands": [],
                "environment_variables": [],
            },
        ),
    ] {
        let original = row(kind);
        assert_eq!(
            retained_reader::is_retained(&original, require_version),
            Ok(true)
        );
        let hydrated = retained_reader::hydrate(&original, require_version)
            .unwrap()
            .unwrap();
        let mut expected = original.clone();
        expected
            .get_document_mut("record")
            .unwrap()
            .insert("draft", draft);
        assert_eq!(hydrated, expected);
        assert!(!original
            .get_document("record")
            .unwrap()
            .contains_key("draft"));
    }
}

#[test]
fn retained_profile_refuses_partial_fences_after_schema_validation() {
    let ordinary = doc! { "account_erasure_fenced": true };
    assert_eq!(
        retained_reader::hydrate(&ordinary, |_| panic!(
            "the ordinary row has no retention marker"
        )),
        Ok(None)
    );

    let mut malformed = row("agent");
    malformed.remove("document_schema_version");
    malformed.insert("account_erasure_retained", false);
    assert_eq!(
        retained_reader::hydrate(&malformed, require_version),
        Err(ProfileStoreError::Corrupt(
            "validator refused schema".into()
        ))
    );

    let refusal = Err(ProfileStoreError::Corrupt(
        "invalid retained Profile erasure tombstone".into(),
    ));
    for field in [
        "account_erasure_fenced",
        "account_erasure_fenced_at",
        "kind",
    ] {
        let mut malformed = row("agent");
        malformed.remove(field);
        assert_eq!(
            retained_reader::hydrate(&malformed, require_version),
            refusal
        );
    }
    for malformed in [
        row("Agent"),
        doc! { "account_erasure_retained": "true", "document_schema_version": 7_i64 },
    ] {
        assert_eq!(
            retained_reader::hydrate(&malformed, require_version),
            refusal
        );
    }
}

#[test]
fn retained_profile_refuses_unredacted_fields_and_preserves_legacy_identity_comparison() {
    let refusal = Err(ProfileStoreError::Corrupt(
        "invalid retained Profile erasure tombstone".into(),
    ));
    let mut stale = row("agent");
    stale.insert("visibility", "public");
    assert_eq!(
        retained_reader::is_retained(&stale, require_version),
        refusal
    );

    for (field, value) in [
        ("owner", "another-owner"),
        ("forked_from", ""),
        ("draft", ""),
        ("retired_at", "2026-11-15T00:00:00Z"),
        ("id", "profile-b"),
        ("id", ""),
    ] {
        let mut malformed = row("agent");
        malformed
            .get_document_mut("record")
            .unwrap()
            .insert(field, value);
        assert_eq!(
            retained_reader::is_retained(&malformed, require_version),
            refusal
        );
    }

    let mut malformed = row("agent");
    malformed.insert("retired_at", "before");
    malformed
        .get_document_mut("record")
        .unwrap()
        .insert("retired_at", "before");
    assert_eq!(
        retained_reader::is_retained(&malformed, require_version),
        refusal
    );

    let mut legacy = row("agent");
    legacy.remove("_id");
    legacy.get_document_mut("record").unwrap().insert("id", "");
    assert_eq!(
        retained_reader::is_retained(&legacy, require_version),
        Ok(true)
    );
}
