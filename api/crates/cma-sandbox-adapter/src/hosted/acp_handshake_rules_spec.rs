verus! {

pub open spec fn attachment_settings_rule<Hello>(
    pinned: bool, greeting: &Greeting<Hello>, context_sequence: Option<u64>, result: AttachSettings,
) -> bool {
    &&& ((result is DeferPermission) <==> pinned)
    &&& ((result is ReplayContext) <==> !pinned && (greeting is Existing) && context_sequence.is_some())
    &&& ((result is Restore) <==> !pinned && (greeting is Fresh || context_sequence.is_none()))
}

pub open spec fn attachment_loaded_rule(
    attachment: SessionAttachment, mode_reloaded: bool, result: bool,
) -> bool {
    result <==> (mode_reloaded || attachment is FreshLoad || attachment is PreparedRebind)
}

pub open spec fn mode_repair_inputs_rule<R, E>(
    repair: Option<R>, error: Option<&E>, result: Option<(R, &E)>,
) -> bool {
    match (repair, error) {
        (Some(repair), Some(error)) => result == Some((repair, error)),
        _ => result is None,
    }
}

pub open spec fn missing_mode_session_rule(
    error: &ModeError, expected_details: &str, result: bool,
) -> bool {
    result <==> {
        &&& error.error_fields == Some(3)
        &&& error.code == Some(-32603i64)
        &&& error.data_fields == Some(1)
        &&& error.message.is_some()
        &&& error.message.unwrap()@ == "Internal error"@
        &&& error.details.is_some()
        &&& error.details.unwrap()@ == expected_details@
    }
}

pub open spec fn mode_recovery_rule(current: &CurrentOpen, result: ModeConfirmation) -> bool {
    &&& ((result is AfterReload) <==> current is Empty)
    &&& ((result is InitialReply) <==> !(current is Empty))
}

pub open spec fn mode_confirmation_rule<E>(
    confirmation: ModeConfirmation, acknowledged: Result<(), E>, result: Result<bool, E>,
) -> bool {
    match acknowledged {
        Ok(()) => result == Ok(confirmation is AfterReload),
        Err(error) => result == Err(error),
    }
}


pub open spec fn device_authentication_at(bytes: Seq<u8>, index: int) -> bool {
    0 <= index && index + 6 <= bytes.len()
        && bytes[index] == b'd' && bytes[index + 1] == b'e'
        && bytes[index + 2] == b'v' && bytes[index + 3] == b'i'
        && bytes[index + 4] == b'c' && bytes[index + 5] == b'e'
}

pub open spec fn device_authentication_id_rule(bytes: Seq<u8>, allowed: bool) -> bool {
    allowed <==> exists |index: int| #[trigger] device_authentication_at(bytes, index)
}

}
