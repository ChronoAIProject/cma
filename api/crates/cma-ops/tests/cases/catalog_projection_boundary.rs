use cma_ops::catalog_projection::{
    project, CatalogHome, CatalogHomeReceipt, CatalogProjectionDecoder, CatalogSandbox,
};
use cma_ops::catalog_projection_rules::{BACKUPS_COLLECTION, SCHEDULES_COLLECTION};
use cma_sandbox_domain::home_backup::*;
use mongodb::bson::{doc, Bson, Document};
use serde_json::json;
use std::cell::Cell;

#[derive(Default)]
struct Decoder {
    calls: Cell<u32>,
    sandbox: Cell<Option<CatalogSandbox>>,
    schedule: Option<HomeBackupSchedule>,
    backup: Option<HomeBackup>,
}

impl CatalogProjectionDecoder for Decoder {
    fn sandbox(&self, _: &Document) -> Option<CatalogSandbox> {
        self.calls.set(self.calls.get() + 1);
        self.sandbox.take()
    }

    fn schedule(&self, _: Document) -> Option<HomeBackupSchedule> {
        self.calls.set(self.calls.get() + 1);
        self.schedule.clone()
    }

    fn backup(&self, _: Document) -> Option<HomeBackup> {
        self.calls.set(self.calls.get() + 1);
        self.backup.clone()
    }
}

#[test]
fn catalog_refuses_unsafe_nested_values_before_dispatch() {
    let decoder = Decoder::default();
    for unsafe_integer in [-9_007_199_254_740_992_i64, 9_007_199_254_740_992_i64] {
        let row = doc! {"outer": [{"number": Bson::Int64(unsafe_integer)}]};
        for collection in [
            "unknown",
            "sandboxes",
            SCHEDULES_COLLECTION,
            BACKUPS_COLLECTION,
        ] {
            assert_eq!(
                project(&decoder, collection, row.clone()),
                Err("catalog_export_numeric_range")
            );
        }
    }
    let safe = doc! {
        "array": [Bson::Int64(-9_007_199_254_740_991), Bson::Int64(9_007_199_254_740_991)],
        "floating": 9_007_199_254_740_992.0,
    };
    assert_eq!(
        project(&decoder, "Sandbox", safe.clone()),
        Err("catalog_export_invalid_scope")
    );
    assert_eq!(decoder.calls.get(), 0);
    assert_eq!(
        project(&decoder, BACKUPS_COLLECTION, safe),
        Err("catalog_export_invalid_record")
    );
    assert_eq!(decoder.calls.get(), 1);
}

#[test]
fn catalog_sandbox_keeps_only_the_digest_and_original_home() {
    let decoder = Decoder::default();
    for (receipt, output) in [
        (
            Some(CatalogHomeReceipt {
                storage_generation: "generation".into(),
                home_identity: "identity".into(),
                storage_reference: "reference".into(),
            }),
            json!({"storage_generation":"generation","home_identity":"identity","storage_reference":"reference"}),
        ),
        (None, json!(null)),
    ] {
        decoder.sandbox.set(Some(CatalogSandbox {
            id: "sandbox-id".into(),
            owner: "catalog-owner".into(),
            home: Some(CatalogHome {
                released: true,
                receipt,
            }),
        }));
        assert_eq!(
            project(&decoder, "sandboxes", doc! {}).unwrap().to_string(),
            json!({
                "id":"sandbox-id",
                "owner_sha256":"2cce24b2edee547aa2f298e3169f6f0283f474207e8a0164869666e0e62b054d",
                "home":{"released":true,"receipt":output},
            })
            .to_string(),
        );
    }
    decoder.sandbox.set(Some(CatalogSandbox {
        id: "sandbox-id".into(),
        owner: "catalog-owner".into(),
        home: None,
    }));
    assert_eq!(
        project(&decoder, "sandboxes", doc! {}).unwrap().to_string(),
        json!({
            "id":"sandbox-id",
            "owner_sha256":"2cce24b2edee547aa2f298e3169f6f0283f474207e8a0164869666e0e62b054d",
            "home":null,
        })
        .to_string(),
    );
}

#[test]
fn catalog_schedule_keeps_the_exact_json_fields() {
    let decoder = Decoder {
        schedule: Some(HomeBackupSchedule {
            id: "schedule-id".into(),
            home: HomeBackupHome {
                mode: "persistent".into(),
                home_source_id: "schedule-source".into(),
                home_identity: "schedule-home".into(),
                source_reference: None,
            },
            state: HomeBackupScheduleState::Retiring,
            next_due_at: "next".into(),
            last_ready_at: Some("last".into()),
            last_ready_backup_id: Some("ready-id".into()),
            lease: None,
            next_fence: 27,
            in_flight: Some(HomeBackupInFlight {
                backup_id: "in-flight".into(),
                phase: HomeBackupPhase::Creating,
                started_at: "flight-start".into(),
            }),
            revision: 13,
        }),
        ..Decoder::default()
    };
    assert_eq!(
        project(&decoder, SCHEDULES_COLLECTION, doc! {}).unwrap().to_string(),
        json!({
            "id":"schedule-id",
            "home":{"mode":"persistent","home_source_id":"schedule-source","home_identity":"schedule-home","source_reference":null},
            "state":"retiring",
            "next_due_at":"next",
            "last_ready_at":"last",
            "last_ready_backup_id":"ready-id",
            "in_flight":{"backup_id":"in-flight","phase":"creating","started_at":"flight-start"},
            "revision":13,
            "next_fence":27,
            "authority":{"validation":"strict_codec_v1","lease_present":false},
        }).to_string(),
    );
}

#[test]
fn catalog_backup_keeps_the_exact_json_fields() {
    let decoder = Decoder {
        backup: Some(HomeBackup {
            id: "backup-id".into(),
            sandbox_id: "backup-sandbox".into(),
            epoch: 3,
            source: HomeBackupSource {
                home_source_id: "backup-source".into(),
                home_identity: "backup-home".into(),
                runtime_generation: 5,
                runtime_version: "version".into(),
                boot_id: "boot".into(),
            },
            cut: HomeBackupCut {
                requested_at: "request".into(),
                source_creation_time: Some("source-created".into()),
                ready_at: Some("ready".into()),
            },
            storage: HomeBackupStorage {
                snapshot_name: "snapshot".into(),
                snapshot_class: "class".into(),
                source_reference: Some("source-reference".into()),
                restore_size_bytes: Some(17),
            },
            custody: HomeBackupCustody {
                encryption_key_version_id: Some("version-id".into()),
                auth_key_ids: vec!["auth-id".into()],
            },
            retention: HomeBackupRetention {
                class: HomeBackupRetentionClass::Daily,
                expires_at: "expires".into(),
            },
            state: HomeBackupState::Deleted,
            restore_pins: 19,
            lease: Some(HomeBackupLease {
                holder: "private-holder".into(),
                token: "private-token".into(),
                fence: 23,
                expires_at: "lease-expires".into(),
            }),
            next_fence: 29,
            revision: 31,
            failure: Some(HomeBackupFailure::CopyMissing),
            erasure: Some(HomeBackupErasure {
                erased_at: "erased".into(),
                receipt: "erasure-receipt".into(),
            }),
        }),
        ..Decoder::default()
    };
    assert_eq!(
        project(&decoder, BACKUPS_COLLECTION, doc! {}).unwrap().to_string(),
        json!({
            "id":"backup-id","sandbox_id":"backup-sandbox","epoch":3,
            "source":{"home_source_id":"backup-source","home_identity":"backup-home","runtime_generation":5,"runtime_version":"version","boot_id":"boot"},
            "cut":{"requested_at":"request","source_creation_time":"source-created","ready_at":"ready"},
            "storage":{"snapshot_name":"snapshot","snapshot_class":"class","source_reference":"source-reference","restore_size_bytes":17},
            "custody":{"encryption_key_version_id":"version-id","auth_key_ids":["auth-id"]},
            "retention":{"class":"daily","expires_at":"expires"},
            "state":"deleted","restore_pins":19,"next_fence":29,"revision":31,
            "failure":"copy_missing","erasure":{"erased_at":"erased","receipt":"erasure-receipt"},
            "authority":{"validation":"strict_codec_v1","lease_present":true},
        }).to_string(),
    );
}
