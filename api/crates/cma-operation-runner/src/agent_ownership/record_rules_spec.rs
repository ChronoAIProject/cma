verus! {

pub open spec fn stored_owner_identity_result(
    instance: &str, epoch: u64, protocol: u32, result: Result<(), OwnerRecordRefusal>,
) -> bool {
    let named_epoch = instance@.len() > 0 && epoch > 0;
    &&& (result is Ok <==> named_epoch && protocol == PROTOCOL_VERSION)
    &&& (result == Err(OwnerRecordRefusal::InvalidIdentity) <==> !named_epoch)
    &&& (result == Err(OwnerRecordRefusal::IncompatibleProtocol) <==>
        named_epoch && protocol != PROTOCOL_VERSION)
}

pub open spec fn owner_fence_epoch_result(
    protocol: u32, epoch: u64, result: Result<i64, OwnerFenceRefusal>,
) -> bool {
    let compatible = protocol == PROTOCOL_VERSION;
    &&& (result is Ok <==> compatible && 1 <= epoch <= i64::MAX as u64)
    &&& (result matches Ok(stored) ==> stored as int == epoch as int)
    &&& (result == Err(OwnerFenceRefusal::IncompatibleProtocol) <==> !compatible)
    &&& (result == Err(OwnerFenceRefusal::Stale) <==> compatible && epoch == 0)
    &&& (result == Err(OwnerFenceRefusal::EpochOutOfRange) <==>
        compatible && epoch > i64::MAX as u64)
}

}
