//! Inline CMA mark geometry for cacheable, self-contained SVG badges.

/// Paths from the Web pixel mark, with colors supplied by the badge palette.
/// The API image builds independently of the Web source tree.
pub(super) const CMA_MARK: &str = r#"<path fill="var(--badge-mark-edge, var(--badge-mark))" d="M10 4H29V8H34V12H38V31H33V35H28V31H24V35H17V31H12V35H6V31H2V12H6V8H10Z"/>
<path fill="var(--badge-mark)" d="M11 8H28V12H34V31H29V28H24V31H18V28H12V31H6V12H11Z"/>
<path fill="var(--badge-mark-eyes, #1b1a1f)" d="M17 15H20V21H17ZM26 15H29V21H26Z"/>"#;
