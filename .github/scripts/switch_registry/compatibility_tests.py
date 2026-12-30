"""Exercise the registry's scoped compatibility policy with a bundle discard."""


def check_bundle_discard_scope(case):
    path = "api/crates/cma-agent-manager/src/config/feature_switches.rs"
    symbol = "DISCARDED_BUNDLE_MEMBERS"
    key = "CMA_OLD_ENABLED"
    site = {"path": path, "symbol": symbol}
    declaration = f'const {symbol}: &[&str] = &["{key}"];'
    case.write(path, declaration)
    case.gate(1, f"{key}: retired switch in production source")

    entry = next(row for row in case.rows if row["key"] == key)
    entry.pop("removed_revision")
    entry.pop("removal_issue")
    entry.update(
        status="compat_only",
        definition=site,
        compatibility=[{**site, "reason": "discarded_bundle_member", "issue": 1}],
    )
    case.write_rows()
    case.gate()

    diagnostic = f"{key}: compatibility key outside reviewed scope"
    case.mutation(path, declaration.replace(symbol, "SUPPORTED"), diagnostic)
    case.mutation(
        path,
        declaration + f'\nfn read() {{ std::env::var("{key}").ok(); }}',
        diagnostic,
    )
    case.mutation("api/crates/demo/src/other.rs", declaration, diagnostic)
