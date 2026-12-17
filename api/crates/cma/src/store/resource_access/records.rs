use layer2_core::resource_access::{
    ResourceAccessStoreError, ResourceOwner, ResourcePolicyRecord, ResourceSelector, ResourceShare,
};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Document};

use super::super::sandbox_mongo::{read_record, record_bson, signed, DOCUMENT_SCHEMA_VERSION};

pub(in crate::store) fn policy_document(
    record: &ResourcePolicyRecord,
) -> Result<Document, ResourceAccessStoreError> {
    let mut document = policy_projection(record)?;
    document.insert(
        "record",
        record_bson(record).map_err(|_| ResourceAccessStoreError::Corrupt)?,
    );
    Ok(document)
}

fn policy_projection(record: &ResourcePolicyRecord) -> Result<Document, ResourceAccessStoreError> {
    record.validate()?;
    let (kind, subject) = match &record.owner {
        ResourceOwner::Person { subject } => ("person", subject),
        ResourceOwner::Organization { subject } => ("organization", subject),
    };
    Ok(doc! {
        "_id": record.sandbox_id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "owner_kind": kind,
        "owner_subject": subject.as_str(),
        "revision": signed(record.revision, "resource policy revision")
            .map_err(|_| ResourceAccessStoreError::Corrupt)?,
    })
}
pub(in crate::store) fn read_policy(
    document: &Document,
) -> Result<ResourcePolicyRecord, ResourceAccessStoreError> {
    let record = read_record(document).map_err(|_| ResourceAccessStoreError::Corrupt)?;
    checked_policy(document, record)
}

pub(super) fn read_list_policy(
    bytes: &[u8],
) -> Result<ResourcePolicyRecord, ResourceAccessStoreError> {
    #[derive(serde::Deserialize)]
    struct Row {
        record: ResourcePolicyRecord,
        #[serde(flatten)]
        fields: Document,
    }
    let row: Row = tracing::debug_span!(target: "cma.agent_inventory", "bson_decode")
        .in_scope(|| mongodb::bson::deserialize_from_slice(bytes))
        .map_err(|_| ResourceAccessStoreError::Corrupt)?;
    checked_policy(&row.fields, row.record)
}

fn checked_policy(
    fields: &Document,
    record: ResourcePolicyRecord,
) -> Result<ResourcePolicyRecord, ResourceAccessStoreError> {
    check_projection(fields, &policy_projection(&record)?)?;
    Ok(record)
}

pub(in crate::store) fn share_document(
    sandbox_id: &SandboxId,
    record: &ResourceShare,
) -> Result<Document, ResourceAccessStoreError> {
    if !record.validate() {
        return Err(ResourceAccessStoreError::Corrupt);
    }
    let (kind, id) = match &record.selector {
        ResourceSelector::Agent { agent_id } => ("agent", agent_id.as_str()),
        ResourceSelector::Sandbox { sandbox_id } => ("sandbox", sandbox_id.as_str()),
    };
    let mut document = doc! {"_id":&record.id,"document_schema_version":DOCUMENT_SCHEMA_VERSION,"sandbox_id":sandbox_id.as_str(),"selector_kind":kind,"selector_id":id,"target_org_id":record.target_org_id.as_str(),"revoked":record.revoked_at.is_some(),"revision":signed(record.revision,"resource share revision").map_err(|_|ResourceAccessStoreError::Corrupt)?,"record":record_bson(record).map_err(|_|ResourceAccessStoreError::Corrupt)?};
    // Additive projection only for new link records; old documents remain valid
    // without a backfill and continue using their existing organization index.
    if let Some(link) = &record.link {
        document.insert(
            "accepted_subjects",
            link.accepted_subjects
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>(),
        );
    }
    Ok(document)
}
pub(in crate::store) fn read_share(
    sandbox_id: &SandboxId,
    document: &Document,
) -> Result<ResourceShare, ResourceAccessStoreError> {
    let record = read_record(document).map_err(|_| ResourceAccessStoreError::Corrupt)?;
    check_projection(document, &share_document(sandbox_id, &record)?)?;
    Ok(record)
}
fn check_projection(
    document: &Document,
    expected: &Document,
) -> Result<(), ResourceAccessStoreError> {
    if expected
        .iter()
        .any(|(key, value)| key != "record" && document.get(key) != Some(value))
    {
        return Err(ResourceAccessStoreError::Corrupt);
    }
    Ok(())
}

pub(in crate::store) fn receipt_document(
    receipt: &layer2_core::resource_access::ShareMutationReceipt,
) -> Result<Document, ResourceAccessStoreError> {
    receipt.validate()?;
    Ok(
        doc! {"_id":&receipt.operation_id,"document_schema_version":DOCUMENT_SCHEMA_VERSION,"share_id":&receipt.share.id,"sandbox_id":receipt.sandbox_id.as_str(),"record":record_bson(receipt).map_err(|_|ResourceAccessStoreError::Corrupt)?},
    )
}
pub(in crate::store) fn read_receipt(
    document: &Document,
) -> Result<layer2_core::resource_access::ShareMutationReceipt, ResourceAccessStoreError> {
    let record = read_record(document).map_err(|_| ResourceAccessStoreError::Corrupt)?;
    check_projection(document, &receipt_document(&record)?)?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::{
        resource_access::{OrganizationOwnershipEvidence, ResourceActor},
        SubjectId,
    };

    #[test]
    fn organization_policy_reads_require_valid_evidence_and_matching_query_fields() {
        let organization = SubjectId::new("org");
        let policy = ResourcePolicyRecord {
            sandbox_id: SandboxId("sandbox".into()),
            sandbox_created_at: "2026-06-01T00:00:00Z".into(),
            owner: ResourceOwner::Organization {
                subject: organization.clone(),
            },
            organization_evidence: Some(OrganizationOwnershipEvidence {
                issuer: "https://identity.test".into(),
                organization,
                admitted_by: ResourceActor::Human {
                    subject: SubjectId::new("admin"),
                },
                verified_at: "2026-06-01T00:00:00Z".into(),
            }),
            revision: 1,
        };
        let row = policy_document(&policy).unwrap();
        assert_eq!(read_policy(&row).unwrap(), policy);
        let from_list = |row: &Document| read_list_policy(&row.to_vec().unwrap());
        assert_eq!(from_list(&row), Ok(policy));
        for (field, invalid) in [
            ("document_schema_version", DOCUMENT_SCHEMA_VERSION + 1),
            ("revision", 2),
        ] {
            let mut bad = row.clone();
            bad.insert(field, invalid);
            assert_eq!(read_policy(&bad), Err(ResourceAccessStoreError::Corrupt));
            assert_eq!(from_list(&bad), read_policy(&bad));
        }
        for field in [
            "_id",
            "document_schema_version",
            "owner_kind",
            "owner_subject",
            "revision",
            "record",
        ] {
            let mut invalid = row.clone();
            invalid.insert(field, "different");
            assert_eq!(from_list(&invalid), Err(ResourceAccessStoreError::Corrupt));
            assert_eq!(
                read_policy(&invalid),
                Err(ResourceAccessStoreError::Corrupt)
            );
        }
        let mut missing = row;
        missing
            .get_document_mut("record")
            .unwrap()
            .remove("organization_evidence");
        assert_eq!(from_list(&missing), Err(ResourceAccessStoreError::Corrupt));
        assert_eq!(
            read_policy(&missing),
            Err(ResourceAccessStoreError::Corrupt)
        );
    }
}
