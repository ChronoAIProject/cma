//! Inline CMA mark geometry for cacheable, self-contained SVG badges.

/// Paths from the Web pixel mark, with colors supplied by the badge palette.
/// The API image builds independently of the Web source tree.
pub(super) const CMA_MARK: &str = r#"<path fill="var(--badge-mark-edge, var(--badge-mark))" d="M9 4h14v3h4v4h3v14h-3v3h-6v-3h-2v3h-6v-3h-2v3H5v-3H2V11h3V7h4z"/>
<path fill="var(--badge-mark)" d="M10 7h12v3h4v3h2v10h-3v3h-2v-3h-6v3h-2v-3H9v3H7v-3H4V13h2v-3h4z"/>
<path fill="var(--badge-mark-eyes, #18181b)" d="M10 13h3v6h-3zm9 0h3v6h-3z"/>"#;
