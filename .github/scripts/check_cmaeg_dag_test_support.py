"""Cargo dependency section spellings covered by the DAG regressions."""

SECTIONS = (
    "dependencies", "build-dependencies", "dev-dependencies",
    'target.\'cfg(target_os = "windows")\'.dependencies',
    'target.\'cfg(target_os = "linux")\'.build-dependencies',
    "target.wasm32-unknown-unknown.dev-dependencies",
    "build_dependencies", "dev_dependencies",
    'target.\'cfg(target_os = "linux")\'.build_dependencies',
    "target.wasm32-unknown-unknown.dev_dependencies",
)
