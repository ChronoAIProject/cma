use bson::doc;
use cma_access::{execution_erasure::attribution_document, revocations::ExecutionError};
use cma_runtime_wire::resource_execution_protocol::{OpaqueId, ProtocolError};
use cma_types::{resource_access::ResourceOwner, SubjectId};

#[test]
fn attribution_preserves_identity_and_optional_fields() {
    let owner = ResourceOwner::Person {
        subject: SubjectId("owner_a".into()),
    };
    let organization = ResourceOwner::Organization {
        subject: SubjectId("org_a".into()),
    };
    let actor = SubjectId("actor_b".into());
    let share = OpaqueId::new("share_a").unwrap();
    assert_eq!(
        attribution_document("sbx_a", &owner, Some(&actor), Some(&share)),
        Ok(doc! {
            "sandbox_id":"sbx_a",
            "owner_subject":"owner_a",
            "actor_subject":"actor_b",
            "share_id":"share_a",
        })
    );
    assert_eq!(
        attribution_document("sbx_a", &organization, None, Some(&share)),
        Ok(doc! {"sandbox_id":"sbx_a","share_id":"share_a"})
    );
    assert_eq!(
        attribution_document("sbx_a", &owner, None, None),
        Ok(doc! {"sandbox_id":"sbx_a","owner_subject":"owner_a"})
    );
    let invalid = ExecutionError::Protocol(ProtocolError::InvalidIdentity);
    assert_eq!(
        attribution_document(" ", &owner, Some(&actor), Some(&share)),
        Err(invalid.clone())
    );
    assert_eq!(
        attribution_document("sbx_a", &organization, Some(&SubjectId(" ".into())), None),
        Err(invalid)
    );
}
