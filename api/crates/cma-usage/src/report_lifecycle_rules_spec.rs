verus! {

pub open spec fn inventory_status_rule(
    owner: &str, retained: &str, quarantined: bool, live: Option<LiveStatus<'_>>, class: ReportStatusClass,
) -> bool {
    let owned = live matches Some(status) && status.owner@ == owner@;
    let known_retired = !quarantined && !owned && retained@ == "retired"@;
    &&& (class is Known) <==> (!quarantined && owned) || known_retired
    &&& class matches ReportStatusClass::Known(text) ==> {
        &&& known_retired ==> text@ == "retired"@
        &&& live matches Some(status) ==> {
            &&& owned && status.parked ==> text@ == "failed"@
            &&& owned && !status.parked ==> text@ == status.status@
        }
    }
}

pub open spec fn status_filter_rule(class: ReportStatusClass, wanted: &str, matched: bool) -> bool {
    matched <==> (class matches ReportStatusClass::Known(status) && status@ == wanted@)
}

pub open spec fn status_sort_key_rule(class: ReportStatusClass, key: &str) -> bool {
    &&& class matches ReportStatusClass::Known(status) ==> key@ == status@
    &&& class is Unavailable ==> key@ == "unavailable"@
}

pub open spec fn retained_status_sort_rule(
    row_status: &str, lifecycle: Option<RetainedLifecycle<'_>>, key: &str,
) -> bool {
    &&& lifecycle.is_none() ==> key@ == row_status@
    &&& lifecycle matches Some(live) ==> {
        &&& !live.authoritative ==> key@ == "unavailable"@
        &&& live.authoritative && live.parked == Some(true) ==> key@ == "failed"@
        &&& live.authoritative && live.parked != Some(true) && live.status.is_none() ==> key@ == row_status@
        &&& live.status matches Some(status) ==> {
            live.authoritative && live.parked != Some(true) ==> key@ == status@
        }
    }
}

pub open spec fn row_lifecycle_rule(
    owner: &str, retained: &str, observation: LiveObservation<'_>, plan: &RowLifecycle,
) -> bool {
    let current = observation matches LiveObservation::Read(live, _) && live.owner@ == owner@;
    let retired = observation is Absent && retained@ == "retired"@;
    &&& (*plan is Current) <==> current
    &&& (*plan is Retired) <==> retired
    &&& (*plan is Unavailable) <==> !current && !retired
    &&& *plan matches RowLifecycle::Current { status, parked, purpose } ==> {
        observation matches LiveObservation::Read(live, kind) && status@ == live.status@ && parked == live.parked
            && report_operation_purpose_rule(kind, purpose)
    }
}

pub open spec fn lifecycle_batch_size_rule(rows: usize, batch: u32) -> bool {
    &&& rows as int <= u32::MAX as int ==> batch as int == rows as int
    &&& rows as int > u32::MAX as int ==> batch == 200
}

pub open spec fn report_operation_purpose_rule(kind: Option<MajorOpKind>, purpose: Option<&str>) -> bool {
    &&& purpose.is_some() <==> (kind == Some(MajorOpKind::PauseSandbox)
        || kind == Some(MajorOpKind::ReviveSandbox) || kind == Some(MajorOpKind::UpdateSandboxImage))
    &&& purpose matches Some(label) ==> {
        &&& kind == Some(MajorOpKind::PauseSandbox) ==> label@ == "pause"@
        &&& kind == Some(MajorOpKind::ReviveSandbox) ==> label@ == "revive"@
        &&& kind == Some(MajorOpKind::UpdateSandboxImage) ==> label@ == "image_rotation"@
    }
}

pub open spec fn hydration_has_rows_rule(rows: usize, read: bool) -> bool {
    read <==> rows > 0
}

pub open spec fn hydration_reply_rule<T, E, F>(answer: Result<Result<T, E>, F>, result: Option<T>) -> bool {
    &&& result.is_some() <==> (answer matches Ok(Ok(_)))
    &&& answer matches Ok(Ok(observed)) ==> result == Some(observed)
}

pub open spec fn hydration_source_rule(id: Option<&str>, quarantined: bool, source: &Option<HydrationSource<'_>>) -> bool {
    &&& source.is_none() <==> id.is_none()
    &&& *source matches Some(HydrationSource::Hold(raw)) ==> id == Some(raw) && quarantined
    &&& *source matches Some(HydrationSource::Decode(raw)) ==> id == Some(raw) && !quarantined
}

}
