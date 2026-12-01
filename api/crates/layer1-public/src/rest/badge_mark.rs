//! Inline CMA mark geometry for cacheable, self-contained SVG badges.

/// Paths from the Web pixel mark, with colors supplied by the badge palette.
/// The API image builds independently of the Web source tree.
pub(super) const CMA_MARK: &str = r#"<g style="display:var(--badge-light-mark,inline)">
<path fill="var(--badge-mark-edge,var(--badge-mark))" d="M10 4h19v4h-19zM6 8h28v3h-28zM3 11h34v1h-34zM2 12h36v19h-36zM5 31h7v1h-7zM17 31h7v4h-7zM28 31h7v1h-7zM6 32h6v3h-6zM29 32h5v3h-5z"/>
<path fill="var(--badge-mark)" d="M11 8h18v3h-18zM10 11h19v1h-19zM6 12h28v3h-28zM6 15h10v5h-10zM20 15h6v6h-6zM29 15h5v6h-5zM6 20h11v1h-11zM6 21h28v7h-28zM6 28h6v3h-6zM18 28h6v3h-6zM29 28h5v3h-5z"/>
<path fill="var(--badge-mark-eyes,#1b1a1f)" d="M16 15h4v5h-4zM17 20h3v1h-3zM26 15h3v6h-3z"/>
</g>
<g style="display:var(--badge-dark-mark,none)">
<path fill="var(--badge-mark)" d="M10 4h19v3h-19zM10 7h20v1h-20zM6 8h28v3h-28zM3 11h34v1h-34zM2 12h36v19h-36zM3 31h9v1h-9zM17 31h7v3h-7zM28 31h7v1h-7zM6 32h6v3h-6zM29 32h5v3h-5zM17 34h6v1h-6z"/>
<path fill="var(--badge-mark-eyes,#1d1c21)" d="M16 15h4v6h-4zM26 15h3v6h-3z"/>
</g>"#;
