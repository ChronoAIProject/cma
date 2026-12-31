verus! {

pub open spec fn export_release_action_rule<'a>(
    recorded: Option<ExportPodFields<'_>>, actual: ExportPodFields<'a>, version: Option<&'a str>,
    deleting: bool, action: ExportReleaseAction<'a>,
) -> bool {
    let matches = match recorded {
        None => true,
        Some(expected) => expected.digest@ == actual.digest@ && expected.name@ == actual.name@
            && expected.uid@ == actual.uid@,
    };
    let qualified = matches && version is Some && version->Some_0@.len() > 0;
    match action {
        ExportReleaseAction::Refuse => !qualified,
        ExportReleaseAction::Observe => qualified && deleting,
        ExportReleaseAction::Delete { name, uid, version: sent } => qualified && !deleting
            && name == actual.name && uid == actual.uid && version == Some(sent),
    }
}

pub open spec fn export_release_complete_rule(
    original: &str, observed: Option<Option<&str>>, complete: bool,
) -> bool {
    complete <==> match observed {
        None => true,
        Some(Some(uid)) => uid@.len() > 0 && uid@ != original@,
        Some(None) => false,
    }
}

pub open spec fn export_delete_not_found_rule(reason: Option<&str>, complete: bool) -> bool {
    complete <==> reason is Some && reason->Some_0@ == "NotFound"@
}

}
