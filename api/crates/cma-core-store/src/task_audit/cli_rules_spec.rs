verus! {
    pub open spec fn audit_cli_limits_rule(limits: AuditCliLimits) -> bool {
        limits.deadline_seconds == 20
            && limits.server_selection_seconds == 3
            && limits.connect_seconds == 3
    }

    pub open spec fn audit_cli_codec_rule<T>(
        phase: CliCodec, value: Option<T>, result: Result<T, &str>,
    ) -> bool {
        match result {
            Ok(output) => value == Some(output),
            Err(label) => value.is_none()
                && ((phase == CliCodec::Request && label@ == "invalid_selection"@)
                    || (phase == CliCodec::Report && label@ == "invalid_snapshot"@)),
        }
    }
}
