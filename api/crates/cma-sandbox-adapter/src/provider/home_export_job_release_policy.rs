#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_export_job_release_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExportPodFields<'a> {
    pub digest: &'a str,
    pub name: &'a str,
    pub uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExportReleaseAction<'a> {
    Refuse,
    Observe,
    Delete {
        name: &'a str,
        uid: &'a str,
        version: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures export_release_action_rule(recorded, actual, version, deleting, action)))]
pub fn export_release_action<'a>(
    recorded: Option<ExportPodFields<'_>>,
    actual: ExportPodFields<'a>,
    version: Option<&'a str>,
    deleting: bool,
) -> ExportReleaseAction<'a> {
    if let Some(recorded) = recorded {
        if recorded.digest != actual.digest
            || recorded.name != actual.name
            || recorded.uid != actual.uid
        {
            return ExportReleaseAction::Refuse;
        }
    }
    let Some(version) = version else {
        return ExportReleaseAction::Refuse;
    };
    if version.is_empty() {
        return ExportReleaseAction::Refuse;
    }
    if deleting {
        ExportReleaseAction::Observe
    } else {
        ExportReleaseAction::Delete {
            name: actual.name,
            uid: actual.uid,
            version,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures export_release_complete_rule(original, observed, complete)))]
pub fn export_release_complete(original: &str, observed: Option<Option<&str>>) -> bool {
    match observed {
        None => true,
        Some(Some(uid)) => !uid.is_empty() && uid != original,
        Some(None) => false,
    }
}

// kube-core 4.2.1 response.rs uses the exact NotFound reason for Status::is_not_found
// because reason_or_code has no code fallback for a known reason.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures export_delete_not_found_rule(reason, complete)))]
pub fn export_delete_not_found(reason: Option<&str>) -> bool {
    reason == Some("NotFound")
}
