use super::{OwnershipPhase, ReceiverRevocationSource};

pub(super) struct RevokeOnDrop<'a, T: super::TransportAuthority + ?Sized>(
    pub(super) &'a T,
    pub(super) OwnershipPhase,
);

impl<T: super::TransportAuthority + ?Sized> Drop for RevokeOnDrop<'_, T> {
    // formal: no decision — Forward the original ownership phase to receiver revocation.
    fn drop(&mut self) {
        self.0
            .revoke_from(ReceiverRevocationSource::Failure(self.1));
    }
}
