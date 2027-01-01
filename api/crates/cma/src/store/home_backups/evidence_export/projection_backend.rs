//! Route catalog observations through the original application record codecs.
use cma_ops::catalog_projection::{
    self, CatalogHome, CatalogHomeReceipt, CatalogProjectionDecoder, CatalogSandbox,
};
use layer2_core::sandbox::home_backup::{HomeBackup, HomeBackupSchedule};
use mongodb::bson::Document;
use serde_json::Value;

struct ProjectionDecoder;

impl CatalogProjectionDecoder for ProjectionDecoder {
    // formal: blocked — The existing BSON Sandbox codec supplies the typed row, and HomeVolumeAttachment::identity validates the original Home before Ops applies catalog_sandbox_fields. | store::home_backups::tests::evidence_export_tests::export_decodes_all_states_and_removes_payload_and_lease_authority
    fn sandbox(&self, row: &Document) -> Option<CatalogSandbox> {
        let value = crate::store::sandboxes::read_sandbox(row).ok()?;
        let home = match value.lifecycle.home.as_ref() {
            Some(home) => {
                let receipt = match home.receipt.as_ref() {
                    Some(receipt) => {
                        let attachment = layer3_adapter::HomeVolumeAttachment {
                            request: home.request.clone(),
                            receipt: receipt.clone(),
                        };
                        let home_identity = attachment.identity().ok()?;
                        Some(CatalogHomeReceipt {
                            storage_generation: attachment.receipt.storage_generation,
                            home_identity,
                            storage_reference: attachment.receipt.storage_reference,
                        })
                    }
                    None => None,
                };
                Some(CatalogHome {
                    released: home.released,
                    receipt,
                })
            }
            None => None,
        };
        Some(CatalogSandbox {
            id: value.id.as_str().to_owned(),
            owner: value.owner.as_str().to_owned(),
            home,
        })
    }

    // formal: no decision — Forward the original BSON row to the strict Schedule codec.
    fn schedule(&self, row: Document) -> Option<HomeBackupSchedule> {
        super::super::codec::read_schedule(row).ok()
    }

    // formal: no decision — Forward the original BSON row to the strict Backup codec.
    fn backup(&self, row: Document) -> Option<HomeBackup> {
        super::super::codec::read_backup(row).ok()
    }
}

// formal: no decision — Forward the original collection and BSON row with the application's decoder.
pub(in crate::store::home_backups) fn project(
    collection: &str,
    row: Document,
) -> super::Result<Value> {
    catalog_projection::project(&ProjectionDecoder, collection, row)
}
