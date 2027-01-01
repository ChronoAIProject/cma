use cma_sandbox_adapter::{
    native_home_inventory::NativeHomeInventory,
    native_home_inventory_policy::{
        home_inventory_claim_request, home_inventory_prefix, AttachmentRefusal, HomeInventoryPrefix,
    },
};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::api::DynamicObject;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct Reads {
    claims: AtomicUsize,
    members: AtomicUsize,
    volumes: AtomicUsize,
}

impl Reads {
    async fn advance(
        &self,
        cursor: &mut NativeHomeInventory<u8, u8, u8>,
    ) -> Result<Option<Vec<u8>>, &'static str> {
        cursor
            .advance(
                |_| Ok(true),
                async |claim| self.read_origin(claim).await,
                |_| Ok(("member", "home-member".into())),
                async |name| self.read_member(name).await,
                async |name| self.read_volume(name).await,
                |origin, member, volume| self.qualify_attachment(origin, member, volume),
            )
            .await
    }

    async fn read_origin(&self, claim: &u8) -> Result<Option<u8>, &'static str> {
        self.claims.fetch_add(1, Ordering::Relaxed);
        Ok(Some(*claim))
    }

    async fn read_member(&self, name: &str) -> Result<Option<DynamicObject>, &'static str> {
        assert_eq!(name, "member");
        self.members.fetch_add(1, Ordering::Relaxed);
        Ok(None)
    }

    async fn read_volume(&self, name: &str) -> Result<Option<PersistentVolumeClaim>, &'static str> {
        assert_eq!(name, "home-member");
        match self.volumes.fetch_add(1, Ordering::Relaxed) {
            0 => Err("unavailable"),
            _ => Ok(None),
        }
    }

    fn qualify_attachment(
        &self,
        origin: &u8,
        member: Option<DynamicObject>,
        volume: Result<Option<PersistentVolumeClaim>, &'static str>,
    ) -> Result<Option<u8>, AttachmentRefusal<&'static str>> {
        assert!(member.is_none());
        assert!(volume.map_err(AttachmentRefusal::Retry)?.is_none());
        if self.volumes.load(Ordering::Relaxed) == 2 {
            return Err(AttachmentRefusal::Rejected("rejected"));
        }
        Ok(Some(*origin))
    }
}

#[tokio::test]
async fn native_home_inventory_preserves_the_checkpoint() {
    assert!(matches!(
        home_inventory_prefix(true, true, true),
        HomeInventoryPrefix::Refuse
    ));
    assert!(matches!(
        home_inventory_prefix(false, true, true),
        HomeInventoryPrefix::Legacy
    ));
    assert!(matches!(
        home_inventory_prefix(false, false, true),
        HomeInventoryPrefix::Claims
    ));
    assert!(matches!(
        home_inventory_prefix(false, false, false),
        HomeInventoryPrefix::Native
    ));

    assert_eq!(home_inventory_claim_request(false, &7), None);
    assert_eq!(home_inventory_claim_request(true, &7), Some(&7));

    let mut out_of_scope = NativeHomeInventory::<u8, u8, u8>::default();
    out_of_scope.accept_claims(vec![7]);
    assert_eq!(
        out_of_scope
            .advance(
                |claim| {
                    assert_eq!(*claim, 7);
                    Err("foreign scope")
                },
                async |_| panic!("a scope refusal must precede the origin read"),
                |_| panic!("a scope refusal must precede attachment names"),
                async |_| panic!("a scope refusal must precede the member read"),
                async |_| panic!("a scope refusal must precede the volume read"),
                |_, _, _| panic!("a scope refusal must precede attachment validation"),
            )
            .await,
        Err("foreign scope")
    );

    let source = Reads::default();
    let mut cursor = NativeHomeInventory::default();
    cursor.accept_legacy(vec![8]);
    cursor.accept_claims(vec![7]);
    assert_eq!(source.advance(&mut cursor).await, Ok(None));
    assert_eq!(source.advance(&mut cursor).await, Err("unavailable"));
    assert_eq!(source.advance(&mut cursor).await, Err("rejected"));
    assert_eq!(source.claims.load(Ordering::Relaxed), 1);
    assert_eq!(source.members.load(Ordering::Relaxed), 1);
    assert_eq!(source.volumes.load(Ordering::Relaxed), 2);
    assert_eq!(source.advance(&mut cursor).await, Ok(None));
    assert_eq!(source.advance(&mut cursor).await, Ok(None));
    assert_eq!(source.advance(&mut cursor).await, Ok(Some(vec![8, 7])));
    assert_eq!(source.claims.load(Ordering::Relaxed), 2);
    assert_eq!(source.members.load(Ordering::Relaxed), 2);
    assert_eq!(source.volumes.load(Ordering::Relaxed), 3);
}
