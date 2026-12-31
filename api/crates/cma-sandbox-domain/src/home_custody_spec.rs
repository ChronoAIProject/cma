verus! {

pub open spec fn home_sandbox_rule(
    stored: &str,
    requested: &str,
    result: Result<(), SandboxModelError>,
) -> bool {
    result == if stored@ == requested@ {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue { field: "sandbox.home" })
    }
}

pub open spec fn native_home_storage_rule(
    released: bool,
    cleaned: bool,
    assigned: Option<&[u8]>,
    storage: Option<&[u8]>,
    result: Result<(), SandboxModelError>,
) -> bool {
    let storage_bound = match storage {
        Some(storage) => home_storage_reference_rule(assigned, storage, true),
        None => true,
    };
    result == if (!released || cleaned) && storage_bound {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue { field: "sandbox.home" })
    }
}

pub open spec fn retained_home_attachment_rule<Request, Receipt>(
    released: bool,
    request: &Request,
    receipt: Option<&Receipt>,
    result: Option<(&Request, &Receipt)>,
) -> bool {
    result == match receipt {
        Some(saved) if !released => Some((request, saved)),
        _ => None,
    }
}

pub open spec fn native_claim_visible_rule(
    released: bool, pool: Option<NativeClaimState>, result: bool,
) -> bool {
    let has_cleanup = match pool {
        Some(p) => p.cleaned || p.cleanup_started,
        None => false,
    };
    !result == (released || has_cleanup)
}

pub open spec fn native_claim_complete_rule(
    name: &str, uid: &str, version: &str, sandbox: Option<&str>, result: bool,
) -> bool {
    result == (name@.len() > 0 && uid@.len() > 0 && version@.len() > 0
        && (sandbox is None || sandbox->Some_0@.len() > 0))
}

pub open spec fn native_cleanup_recorded_rule<T>(cleaned: bool, cleanup: Option<&T>, result: bool) -> bool {
    result == (cleaned ==> cleanup is Some)
}

pub open spec fn cleanup_claim_matches_rule(
    recorded: Option<NativeClaimIdentity>, observed: Option<NativeClaimIdentity>, result: bool,
) -> bool {
    result == match (recorded, observed) {
        (None, _) => true,
        (Some(r), Some(o)) => {
            &&& r.name@ == o.name@
            &&& r.uid@ == o.uid@
            &&& r.sandbox_name is Some ==> (o.sandbox_name is Some
                && r.sandbox_name->0@ == o.sandbox_name->0@)
        },
        (Some(_), None) => false,
    }
}

pub open spec fn home_storage_reference_rule(
    assigned: Option<&[u8]>, storage: &[u8], result: bool,
) -> bool {
    result == match assigned {
        None => false,
        Some(name) => storage@.len() == name@.len() + 5
            && storage@.take(5) =~= seq![b'h', b'o', b'm', b'e', b'-']
            && forall |i: int| 0 <= i < name@.len() ==> #[trigger] name@[i] == storage@[i + 5],
    }
}

}
