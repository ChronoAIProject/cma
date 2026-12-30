use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn repair_request_rule(
    source: bool, predecessor: bool, digest: bool, minute: u64, accepted: bool,
) -> bool {
    accepted <==> source && predecessor && digest && minute % 60 == 0
        && (minute as int + 60) * 1000 <= i64::MAX
}

pub open spec fn repair_manifest_rule(
    index: RepairManifestIndex<'_>, requested: RepairScope<'_>, accepted: bool,
) -> bool {
    accepted <==> {
        &&& index.version == 1
        &&& !index.has_hold
        &&& index.minute == requested.minute
        &&& index.stream.spec_bytes() == requested.stream.spec_bytes()
        &&& index.source.spec_bytes() == requested.source.spec_bytes()
        &&& index.epoch.spec_bytes() == requested.epoch.spec_bytes()
        &&& index.owner.spec_bytes() == requested.owner.spec_bytes()
        &&& index.issuer.spec_bytes() == requested.issuer.spec_bytes()
        &&& index.namespace.spec_bytes() == requested.namespace.spec_bytes()
        &&& index.sandbox.spec_bytes() == requested.sandbox.spec_bytes()
    }
}

pub open spec fn repair_head_rule(
    event: &str, predecessor: &str, resource_matches: bool, accepted: bool,
) -> bool {
    accepted <==> resource_matches && event.spec_bytes() == predecessor.spec_bytes()
}

}
