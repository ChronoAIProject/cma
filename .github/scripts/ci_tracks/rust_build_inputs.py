"""Reviewed inputs for exact Rust build programs and generated includes."""

import hashlib
from dataclasses import dataclass


@dataclass(frozen=True)
class BuildReview:
    target: str
    code: dict[str, str]
    reads: tuple[str, ...]
    generated_consumers: frozenset[str]


# The runtime wire generator reads one package-local declaration, passes its bytes
# to the pinned helper, and exports the validated versions to rustc. Pin the
# consuming source as well.
REVIEWED = {
    'api/crates/cma-runtime-wire': BuildReview(
        target='build.rs',
        code={
            'build.rs': '8a8808791d2f2b6efe618588a5dc9a9fe466c8772a3f68efeef1cf88d737310d',
            'build/runtime_versions.rs': '6cb6993ee0801b7b0a6f26f7d3a52faf80983e6563976535fe08dadbf5b54432',
            'src/runtime_versions.rs': '4779ac469f9bae977afe8af9d9b015e265e9ad5e903dee0275ad17a9ff5f5375',
        },
        reads=('runtime-versions.json',),
        generated_consumers=frozenset(),
    ),
}


def inputs(root, directory, targets):
    review = REVIEWED.get(directory)
    if review is None or targets != {f'{directory}/{review.target}'}:
        return None
    base = root.resolve() / directory
    for relative, expected in review.code.items():
        path = base / relative
        if (not path.is_file() or path.resolve() != path
                or hashlib.sha256(path.read_bytes()).hexdigest() != expected):
            return None
    for relative in review.reads:
        path = base / relative
        if not path.is_file() or path.resolve() != path:
            return None
    return ({f'{directory}/{relative}' for relative in (*review.code, *review.reads)},
            {f'{directory}/{relative}' for relative in review.generated_consumers})
