use cma_core_store::workspace_revival::{prepare_workspace_revival, rules::*};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::DeterministicKeyTree;
use mongodb::bson::{doc, Document};

use crate::legacy_receipts::sandbox;

#[test]
fn revival_rules_keep_the_epoch_and_advance_one_event() {
    for (stored, epoch) in [(None, 0), (Some(1), 1), (Some(i64::MAX), i64::MAX as u64)] {
        assert_eq!(revival_epoch(stored), epoch);
    }
    for (stored, next) in [
        (None, None),
        (Some(0), Some(1)),
        (Some(7), Some(8)),
        (Some(i64::MAX), None),
    ] {
        assert_eq!(revival_sequence(stored), next);
    }
}

fn epoch(row: &Document) -> Result<Option<i64>, SandboxStoreError> {
    row.get_i64("owner_epoch")
        .map(Some)
        .or_else(|_| match row.contains_key("owner_epoch") {
            true => Err(SandboxStoreError::Conflict),
            false => Ok(None),
        })
}

#[test]
fn one_workspace_revives_its_parent_under_one_operation() {
    let parent = sandbox("sbx_a");
    let prepare =
        |row: Document, workspace| prepare_workspace_revival(&parent, &row, workspace, epoch);
    let first = prepare(doc! {"owner_epoch": 3_i64}, "wks_a").unwrap();
    assert_eq!(first.owner_epoch, 3);
    assert_eq!(
        first.operation_id,
        DeterministicKeyTree::new("sbx_a", "wks_a", parent.revision)
            .supervisor_operation_key("workspace-admission.revive")
            .to_string()
    );
    let again = prepare(doc! {}, "wks_a").unwrap();
    assert_eq!(again.owner_epoch, 0);
    assert_eq!(again.operation_id, first.operation_id);
    let other = prepare(doc! {}, "wks_b").unwrap();
    assert_ne!(other.operation_id, first.operation_id);
    let refused = prepare(doc! {"owner_epoch": "3"}, "wks_a");
    assert_eq!(refused.err(), Some(SandboxStoreError::Conflict));
}
