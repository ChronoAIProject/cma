pub fn supported_action(event: &str, action: &str) -> bool {
    matches!(event, "issues" | "pull_request")
        && (matches!(
            action,
            "opened"
                | "edited"
                | "closed"
                | "reopened"
                | "labeled"
                | "unlabeled"
                | "assigned"
                | "unassigned"
                | "milestoned"
                | "demilestoned"
                | "locked"
                | "unlocked"
        ) || (event == "issues"
            && matches!(
                action,
                "deleted" | "transferred" | "pinned" | "unpinned" | "typed" | "untyped"
            ))
            || (event == "pull_request"
                && matches!(
                    action,
                    "synchronize"
                        | "ready_for_review"
                        | "converted_to_draft"
                        | "review_requested"
                        | "review_request_removed"
                        | "auto_merge_enabled"
                        | "auto_merge_disabled"
                        | "enqueued"
                        | "dequeued"
                )))
}

pub fn valid_ref(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
