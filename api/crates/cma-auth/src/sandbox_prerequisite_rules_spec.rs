verus! {

pub open spec fn sandbox_access_has_text(access: Option<&str>) -> bool {
    access matches Some(value)
        && (exists |i: int| 0 <= i < value@.len() && !(#[trigger] value@[i]).is_whitespace())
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
            result == if sandbox_access_has_text(access) { Ok(()) } else { Err(Unavailable) }
        },
        AccessLifetime(remaining) => {
            let live = exists |nanos: u128| remaining == Some(nanos) && nanos > 0;
            result == if live { Ok(()) } else { Err(Unavailable) }
        },
    }
}

}
