use crate::lease::lease_facts;
use crate::runtime_binding::{runtime_binding_text_shape, runtime_boot_id_shape_rule};
use crate::sandbox_operation::sandbox_operation_owns_work;
use cma_types::clock::checked::timestamp;
use vstd::utf8::encode_utf8;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn suspended_binding_fits(
    retained: &RuntimeBinding, has_live_runtime: bool, high_water: u64,
) -> bool {
    !has_live_runtime
        && runtime_boot_id_shape_rule(retained, true)
        && runtime_binding_text_shape(retained.runtime_id@)
        && runtime_binding_text_shape(retained.runtime_version@)
        && !timestamp(encode_utf8(retained.bound_at@), None)
        && retained.provision_generation is Some
        && 0 < retained.provision_generation->0 <= high_water
}

#[verifier::prophetic]
pub open spec fn suspended_home_observation_defined<'a, Home, Attach: FnOnce(&'a Home) -> bool>(
    retained: Option<&RuntimeBinding>, has_live_runtime: bool, high_water: u64,
    home: Option<(bool, &'a Home)>, attached: Attach,
) -> bool {
    retained is Some && suspended_binding_fits(retained->0, has_live_runtime, high_water)
        && home is Some && !(home->0).0 ==> {
        let args = ((home->0).1,);
        attached.requires(args) && attached.ensures(args, true) != attached.ensures(args, false)
    }
}

#[verifier::prophetic]
pub open spec fn suspended_runtime_rule<'a, Home, Attach: FnOnce(&'a Home) -> bool>(
    retained: Option<&RuntimeBinding>, has_live_runtime: bool, high_water: u64,
    home: Option<(bool, &'a Home)>, attached: Attach, status: SandboxStatus,
    result: Result<(), SandboxModelError>,
) -> bool {
    let admitted = retained is None || (suspended_binding_fits(retained->0, has_live_runtime, high_water)
        && home is Some && !(home->0).0 && attached.ensures(((home->0).1,), true)
        && (status is Paused || status is Reviving || status is Rotating
            || status is Failed || status is Retiring));
    result == if admitted {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue { field: "sandbox.lifecycle.execution" })
    }
}

#[verifier::prophetic]
pub open spec fn resume_target_observation_defined<'a, Target: FnOnce() -> Option<&'a str>>(
    previous: Option<&RuntimeBinding>, proposed: &RuntimeBinding, target: Target,
) -> bool {
    previous is Some && proposed.runtime_id@ == previous->0.runtime_id@ ==> {
        &&& target.requires(())
        &&& exists|version: Option<&'a str>| #[trigger] target.ensures((), version)
        &&& forall|first: Option<&'a str>, second: Option<&'a str>|
            #[trigger] target.ensures((), first) && #[trigger] target.ensures((), second) ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn resumed_binding_rule<'a, Target: FnOnce() -> Option<&'a str>>(
    previous: Option<&RuntimeBinding>, proposed: &RuntimeBinding, target: Target,
    result: Result<(), SandboxModelError>,
) -> bool {
    let admitted = previous is None || {
        let previous = previous->0;
        &&& proposed.runtime_id@ == previous.runtime_id@
        &&& (target.ensures((), None) && proposed.runtime_version@ == previous.runtime_version@
            || exists|version: &str| #[trigger] target.ensures((), Some(version))
                && proposed.runtime_version@ == version@)
        &&& proposed.provision_generation is Some
        &&& (previous.provision_generation is Some ==>
            proposed.provision_generation->0 > previous.provision_generation->0)
        &&& proposed.boot_id is Some
        &&& (previous.boot_id is Some ==> proposed.boot_id->0@ != previous.boot_id->0@)
    };
    result == if admitted {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue { field: "sandbox.lifecycle.execution" })
    }
}

pub open spec fn suspension_publication_rule(
    status: SandboxStatus, has_runtime: bool, has_recovery: bool,
    lease: Option<&ActiveOpLease>, holder: &str, fence: u64, at: &str,
    result: Result<(), SandboxModelError>,
) -> bool {
    let admitted = status is Pausing && has_runtime && has_recovery && lease is Some && {
        let custody = lease_facts(lease->0);
        &&& sandbox_operation_owns_work(status, custody.1, true)
        &&& custody.1 is PauseSandbox
        &&& custody.7 is Executing
        &&& custody.4 == holder@
        &&& custody.2 == fence
        &&& exists|seconds: u64| #[trigger] timestamp(at.spec_bytes(), Some(seconds))
            && (seconds as int) * 1_000 <= i64::MAX
            && (seconds as int) * 1_000 < custody.5
            && (seconds as int) * 1_000 < custody.6
    };
    result == if admitted {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue { field: "sandbox.lifecycle.execution" })
    }
}

} // verus!
