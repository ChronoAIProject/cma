use cma_sandbox_adapter::home_export_job_release_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_export_release_action(
    recorded: Option<ExportPodFields<'_>>, actual: ExportPodFields<'_>,
    version: Option<&str>, deleting: bool,
) {
    let action = export_release_action(recorded, actual, version, deleting);
    let ghost changed = recorded is Some && (recorded->Some_0.digest@ != actual.digest@
        || recorded->Some_0.name@ != actual.name@ || recorded->Some_0.uid@ != actual.uid@);
    let ghost invalid = changed || version is None
        || (version is Some && version->Some_0@.len() == 0);
    assert((action is Refuse) == invalid // checks export_release_action_rule with check_export_release_action in exporter_release_uses_exact_provider_observations
        && ((action is Observe) == (!invalid && deleting))
        && (!invalid && !deleting ==> action == ExportReleaseAction::Delete {
            name: actual.name, uid: actual.uid, version: version->Some_0,
        }));
    proof {
        reveal_strlit("d"); reveal_strlit("pod"); reveal_strlit("uid");
        reveal_strlit("replacement"); reveal_strlit("01"); reveal_strlit("");
    }
    let actual = ExportPodFields { digest: "d", name: "pod", uid: "uid" };
    let foreign = ExportPodFields { uid: "replacement", ..actual };
    let exact = export_release_action(Some(actual), actual, Some("01"), false);
    let pending = export_release_action(Some(actual), actual, Some("01"), true);
    let wrong = export_release_action(Some(foreign), actual, Some("01"), false);
    let missing = export_release_action(None, actual, Some(""), true);
    assert(exact == ExportReleaseAction::Delete { name: "pod", uid: "uid", version: "01" }
        && pending is Observe && wrong is Refuse && missing is Refuse);
}

pub fn check_export_release_complete(original: &str, observed: Option<Option<&str>>) {
    let complete = export_release_complete(original, observed);
    assert(complete == (observed is None || (observed is Some && observed->Some_0 is Some // checks export_release_complete_rule with check_export_release_complete in exporter_release_uses_exact_provider_observations
        && observed->Some_0->Some_0@.len() > 0 && observed->Some_0->Some_0@ != original@)));
    proof { reveal_strlit("old"); reveal_strlit("new"); reveal_strlit(""); }
    let absent = export_release_complete("old", None);
    let replacement = export_release_complete("old", Some(Some("new")));
    let current = export_release_complete("old", Some(Some("old")));
    let no_uid = export_release_complete("old", Some(None));
    let empty_uid = export_release_complete("old", Some(Some("")));
    assert(absent && replacement && !current && !no_uid && !empty_uid);
}

pub fn check_export_delete_not_found(reason: Option<&str>) {
    let complete = export_delete_not_found(reason);
    assert(!complete == (reason is None || reason->Some_0@ != "NotFound"@)); // checks export_delete_not_found_rule with check_export_delete_not_found in exporter_release_uses_exact_provider_observations
    proof { reveal_strlit("NotFound"); reveal_strlit("Notfound"); }
    let absent = export_delete_not_found(Some("NotFound"));
    let case_changed = export_delete_not_found(Some("Notfound"));
    let transport = export_delete_not_found(None);
    assert(absent && !case_changed && !transport);
}

}
