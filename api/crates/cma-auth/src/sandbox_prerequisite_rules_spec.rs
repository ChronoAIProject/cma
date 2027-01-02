verus! {

pub open spec fn legacy_renewal_available_result(observed: Option<bool>, result: bool) -> bool {
    result <==> (observed matches Some(has_text) && has_text)
}

pub open spec fn sandbox_auth_checkpoint_result(
    observed: SandboxAuthCheckpoint<'_>, result: Result<(), SandboxAuthRefusal>,
) -> bool {
    use SandboxAuthCheckpoint::*;
    use SandboxAuthRefusal::{SetupRequired, Unavailable};

    match observed {
        Mode { provider } => result == if provider { Ok(()) } else { Err(Unavailable) },
        Subject { expected, stored } => match stored {
            None => result == Err(SetupRequired),
            Some(owner) => {
                result == if owner@ == expected@ { Ok(()) } else { Err(Unavailable) }
            },
        },
        BeforeRefresh { renewable } | AfterRefresh { renewable } => {
            result == if renewable { Ok(()) } else { Err(SetupRequired) }
        },
        AccessToken(access) => {
            let has_text = access matches Some(observed) && observed;
            result == if has_text { Ok(()) } else { Err(Unavailable) }
        },
        AccessLifetime(remaining) => {
            let live = exists |nanos: u128| remaining == Some(nanos) && nanos > 0;
            result == if live { Ok(()) } else { Err(Unavailable) }
        },
    }
}

}
