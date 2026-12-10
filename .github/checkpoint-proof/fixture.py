"""Build a reproducible, dependency-free two-crate rustc workload on a hosted runner."""
import json
import os
from pathlib import Path
import sys
from types import SimpleNamespace

sys.path.insert(0, str(Path(".github/scripts").resolve()))
from staging_cd_build_cache import BuildCache
from staging_cd_build_cargo_keys import identity
from staging_cd_cargo_artifact import unpack
from staging_cd_interrupted_cargo import checkpoint

root = Path(os.environ["RUNNER_TEMP"]) / "cma-build-cache"
root.mkdir(exist_ok=True)
key = identity(Path.cwd(), "am")
mode = sys.argv[1]
if mode == "generate":
    ctx = Path(os.environ["RUNNER_TEMP"]) / "fixture"
    ctx.mkdir()
    (ctx / "Cargo.toml").write_text('[workspace]\nresolver="2"\nmembers=["seed","last"]\n')
    for crate, count in (("seed", 2100), ("last", 3400)):
        folder = ctx / crate
        (folder / "src").mkdir(parents=True)
        (folder / "Cargo.toml").write_text(f'[package]\nname="{crate}"\nversion="0.1.0"\nedition="2021"\n')
        with (folder / "src/lib.rs").open("w") as f:
            for i in range(1, count + 1):
                body = "".join(f'x = (x.rotate_left({(i+j)%57+1}) ^ x.wrapping_mul({i*j+17})).wrapping_add({j});\n' for j in range(1, 25))
                f.write(f'#[inline(never)] pub fn item_{i}(mut x: u64) -> u64 {{\n{body}x\n}}\n')
    (ctx / "Dockerfile").write_text("""FROM rust:1.96.1-alpine
WORKDIR /build
COPY . .
ARG CRATE
ARG ROUND
ENV CARGO_INCREMENTAL=1
RUN --mount=type=cache,id=cma-api-target-amd64,target=/build/target,sharing=locked set -eu; echo "$ROUND"; cargo build -vv --offline --release -p "$CRATE"
""")
elif mode == "record":
    (root / "building.json").write_text(json.dumps(dict(namespace=sys.argv[2], prefix=key.prefix, family=key.family)))
elif mode == "save":
    name = checkpoint(root, "am")
    assert name
    print("artifact="+name, file=open(os.environ["GITHUB_OUTPUT"], "a"))
elif mode == "load":
    data = json.loads(Path(sys.argv[2]).read_text())
    unpack(Path(sys.argv[3]), data, root / "accepted", key.family, exact_prefix=key.prefix, interrupted=True)
    cache = SimpleNamespace(key=key, accepted=root / "accepted")
    assert BuildCache.restore(cache) and cache.restore_result == "partial"
    print("namespace="+cache.namespace, file=open(os.environ["GITHUB_OUTPUT"], "a"))
    archive = cache.accepted / "target.tar.gz"
    with archive.open("r+b") as stream:
        first = stream.read(1)
        stream.seek(0)
        stream.write(bytes([first[0] ^ 1]))
    assert not BuildCache.restore(cache) and cache.restore_result == "miss"
    print("Verified target-only partial restore; modified archive refused.")
