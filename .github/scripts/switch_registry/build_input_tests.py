"""Mutate the same generated-input admission used by the registry CLI."""

from hashlib import sha256
from unittest.mock import patch

from ci_tracks.rust_build_inputs import REVIEWED, BuildReview

from .source_inputs import REVIEWED_GENERATOR_DATA

PACKAGE = "api/crates/demo"
BUILD = PACKAGE + "/build.rs"
CONSUMER = PACKAGE + "/src/generated.rs"
INPUT = PACKAGE + "/declaration.json"
SOURCE = 'include!(concat!(env!("OUT_DIR"), "/generated.rs"));\n'


def check_reviewed_generator(case, entrypoint):
    source = (case.root / entrypoint).read_text()
    case.write(entrypoint, source + "\nmod generated;\n")
    case.write(BUILD, "fn main() {}\n")
    case.write(CONSUMER, SOURCE)
    case.write(INPUT, '{"version": 1}\n')
    review = BuildReview(
        target="build.rs",
        code={
            name.removeprefix(PACKAGE + "/"): sha256(
                (case.root / name).read_bytes()
            ).hexdigest()
            for name in [BUILD, CONSUMER]
        },
        reads=("declaration.json",),
        generated_consumers=frozenset({"src/generated.rs"}),
    )
    data = {INPUT: sha256((case.root / INPUT).read_bytes()).hexdigest()}
    with (
        patch.dict(REVIEWED, {PACKAGE: review}),
        patch.dict(REVIEWED_GENERATOR_DATA, {PACKAGE: data}),
    ):
        case.gate()
        diagnostic = "unable to analyze checked input"
        case.mutation(INPUT, '{"version": 2}\n', diagnostic)
        case.mutation(BUILD, "fn main() { let _ = 1; }\n", diagnostic)
        case.mutation(
            CONSUMER, SOURCE.replace("generated.rs", "alternate.rs"), diagnostic
        )
        case.mutation(entrypoint, source + "\nmod generated;\n" + SOURCE, diagnostic)
        manifest = PACKAGE + "/Cargo.toml"
        case.mutation(
            manifest,
            (case.root / manifest).read_text() + 'build = "alternate.rs"\n',
            diagnostic,
        )
