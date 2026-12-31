verus! {
    pub open spec fn audit_selection_input_rule(bytes: usize, allowed: bool) -> bool {
        allowed <==> bytes <= 512
    }

    pub open spec fn audit_timestamp_rule(seconds: u64, supplied: &str, rendered: &str, selection: Option<u64>) -> bool {
        (supplied@ == rendered@ ==> selection == Some(seconds))
            && (supplied@ != rendered@ ==> selection.is_none())
    }

    pub open spec fn audit_bounds_rule(
        from: u64, to: Option<u64>, overdue_seconds: u64, observed: u64, bounds: AuditBounds,
    ) -> bool {
        let valid = (to.is_none() || to.unwrap() > from) && 60 <= overdue_seconds <= 604_800;
        match bounds {
            AuditBounds::Invalid => !valid,
            AuditBounds::NotStarted => valid && observed < from,
            AuditBounds::Read { from: lower, through } =>
                valid && from <= observed && lower == from && through <= observed
                    && (to.is_none() || through <= to.unwrap())
                    && (through == observed || to.is_some() && through == to.unwrap()),
        }
    }

    pub open spec fn audit_report_class_rule(result: &str, class: AuditReportClass) -> bool {
        let terminal = result@ == "verified_terminal"@ || result@ == "receipt_terminal"@;
        (class == AuditReportClass::Unfinished <==> result@ == "unfinished"@)
            && (class == AuditReportClass::Terminal <==> terminal)
            && (class == AuditReportClass::Exception <==> result@ != "unfinished"@ && !terminal)
    }

    pub open spec fn audit_report_entry_rule(
        class: AuditReportClass, overdue: bool, age: Option<u64>, oldest: u64, plan: AuditReportEntry,
    ) -> bool {
        let newest = plan.oldest_unfinished_age;
        let included_age = if class == AuditReportClass::Terminal || age.is_none() {
            oldest
        } else {
            age.unwrap()
        };
        newest >= oldest && newest >= included_age && (newest == oldest || newest == included_age)
            && (plan.exception <==> overdue || class == AuditReportClass::Exception)
    }

    pub open spec fn audit_counter_next_rule(current: u64, increment: bool, next: Option<u64>) -> bool {
        let total = current as int + if increment { 1int } else { 0int };
        match next {
            Some(n) => n as int == total,
            None => total > u64::MAX,
        }
    }

    pub open spec fn audit_observed_age_rule(admitted: u64, observed: u64, age: u64) -> bool {
        (observed < admitted ==> age == 0)
            && (observed >= admitted ==> age as int + admitted as int == observed as int)
    }

    pub open spec fn audit_overdue_rule(result: &str, age: Option<u64>, threshold: u64, overdue: bool) -> bool {
        overdue <==> result@ != "verified_terminal"@ && result@ != "receipt_terminal"@
            && age.is_some() && age.unwrap() >= threshold
    }

    pub open spec fn audit_metrics_incomplete_rule(result: &str, count: u64, incomplete: bool) -> bool {
        incomplete <==> count > 0
            && result@ != "unfinished"@ && result@ != "verified_terminal"@ && result@ != "receipt_terminal"@
    }

    pub open spec fn audit_sample_deadline_rule(seconds: u64) -> bool {
        seconds == 10
    }

    pub open spec fn audit_sample_outcome_rule<T>(
        observed: Option<Result<T, &'static str>>, sample: AuditSample<T>,
    ) -> bool {
        &&& observed matches Some(Ok(value)) ==> sample.outcome@ == "success"@ && sample.result == Ok(value)
        &&& observed matches Some(Err(error)) ==> sample.outcome@ == error@ && sample.result == Err(error)
        &&& observed.is_none() ==> sample.outcome@ == "timeout"@ && sample.result == Err("timeout")
    }

    pub open spec fn evidence_read_name_rule(kind: EvidenceRead, name: &str) -> bool {
        match kind {
            EvidenceRead::Agent => name@ == "agent_lookup"@,
            EvidenceRead::SegmentedPoint => name@ == "segmented_point_lookup"@,
            EvidenceRead::LegacyIntegrityPoint => name@ == "legacy_integrity_point_lookup"@,
            EvidenceRead::LegacyScan => name@ == "legacy_scan"@,
        }
    }

    pub open spec fn partial_evidence_read_rule(
        active: Option<(EvidenceRead, u64)>, partial: (Option<&'static str>, Option<u64>),
    ) -> bool {
        &&& active.is_none() ==> partial.0.is_none() && partial.1.is_none()
        &&& active matches Some((kind, elapsed)) ==> partial.0.is_some()
            && evidence_read_name_rule(kind, partial.0.unwrap()) && partial.1 == Some(elapsed)
    }
}
