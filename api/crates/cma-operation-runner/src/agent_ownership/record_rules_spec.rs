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

pub open spec fn receiver_diagnostics_setting_result(
    setting: ReceiverDiagnosticsSetting<'_>, result: ReceiverDiagnosticsMode,
) -> bool {
    let true_text = setting matches ReceiverDiagnosticsSetting::Text(text) && text@ == "true"@;
    let false_text = setting matches ReceiverDiagnosticsSetting::Text(text) && text@ == "false"@;
    &&& (result is Enabled <==> true_text)
    &&& (result is Disabled <==> (setting is Absent || false_text))
    &&& (result is Invalid <==> !(true_text || false_text || setting is Absent))
}

pub open spec fn member_instance_result(instance: &[u8], accepted: bool) -> bool {
    accepted <==> 1 <= instance@.len() <= 128
}

pub open spec fn member_relay_result(relay: MemberRelay<'_>, capacity: u32, accepted: bool) -> bool {
    accepted <==> {
        let http_origin = relay.scheme@ == "http"@ || relay.scheme@ == "https"@;
        let extras = relay.username@.len() > 0 || relay.has_password || relay.has_query || relay.has_fragment;
        http_origin && relay.has_host && !extras && relay.path@ == "/"@
            && relay.address_bytes <= 2_048 && capacity > 0
    }
}

}
