verus! {

pub open spec fn recovery_admission_source_rule(source: SourceFormat, has_bootstrap: bool, ready: bool) -> bool {
    ready == (source is Segmented || has_bootstrap)
}

}
