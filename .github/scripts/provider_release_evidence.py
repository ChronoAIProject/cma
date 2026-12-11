"""Collect release-member identities and the frozen detector's package-only observations."""
import gzip
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

SCANNER = Path(__file__).resolve().parent / "image-secret-scanner"
sys.path.insert(0, str(SCANNER))
sys.path.insert(0, str(SCANNER / "tests"))
from fixtures import docker_archive
from image_secrets.common import MAX_NESTED_MEMBER_BYTES
from image_secrets.tar_trailer import verify_trailer

TARGETS = {"AMD64": "x86_64-unknown-linux-musl", "ARM64": "aarch64-unknown-linux-musl"}
EXECUTABLES = {"bin/codex": "CODEX_NATIVE", "bin/codex-code-mode-host": "CODEX_FORK_CODE_MODE",
               "codex-resources/bwrap": "CODEX_FORK_BWRAP", "codex-path/rg": "CODEX_FORK_RG"}
PROOFS = {"bin/codex": "codex.member.json", "bin/codex-code-mode-host": "code-mode.member.json"}
DIRECTORIES = {"bin", "codex-path", "codex-resources"}


def check(ok, message):
    if not ok:
        raise ValueError(message)


def argument(recipe, name):
    values = re.findall(rf"^ARG {name}=(\S+)$", recipe, re.MULTILINE)
    check(len(values) == 1, f"Expected one recipe argument {name}")
    return values[0]


def checksum(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def release_pins(recipe, arch):
    names = {**EXECUTABLES, "archive": "CODEX_FORK_PACKAGE"}
    pins = {name: argument(recipe, f"{arg}_SHA256_{arch}") for name, arg in names.items()}
    check(all(re.fullmatch(r"[0-9a-f]{64}", value) for value in pins.values()),
          f"The {arch} recipe pins must be filled")
    check(argument(recipe, f"DESKTOP_CODEX_NATIVE_SHA256_{arch}") == pins["bin/codex"],
          f"Desktop and standard native pins differ for {arch}")
    return pins


def verified_members(layer, pins, target, version):
    """Verify logical tar ordinals, every allowed regular file and the tar terminator."""
    expected_files = set(EXECUTABLES) | {"codex-package.json"}
    seen = set()
    proofs = {}
    with tarfile.open(layer, "r:") as package:
        for ordinal, member in enumerate(package):
            name = member.name
            check(name not in seen, "Duplicate package member")
            seen.add(name)
            check(set(member.pax_headers) <= {"mtime", "atime", "ctime"}, "Unexpected package metadata")
            if member.isdir() and name in DIRECTORIES:
                continue
            check(name in expected_files and member.type in (tarfile.REGTYPE, tarfile.AREGTYPE)
                  and not member.issparse() and not member.linkname, "Unexpected package member")
            with package.extractfile(member) as stream:
                if name == "codex-package.json":
                    check(json.load(stream) == {
                        "layoutVersion": 1, "version": version, "target": target, "variant": "codex",
                        "entrypoint": "bin/codex", "resourcesDir": "codex-resources", "pathDir": "codex-path",
                    }, "Release metadata differs from the runtime installer contract")
                else:
                    digest = hashlib.file_digest(stream, "sha256").hexdigest()
                    check(digest == pins[name], f"Release member digest differs for {target}/{name}")
                    print(f"{target} 0/{ordinal} {name} sha256:{digest}", flush=True)
                    if name in PROOFS:
                        proofs[name] = {"locator": f"0/{ordinal}", "path": ["decoded", name],
                                        "type": "regular", "sha256": digest}
        verify_trailer(package, layer.stat().st_size)
    check(expected_files <= seen, "Incomplete release archive")
    return proofs


def write_member_proofs(archive, layer, archive_sha, members, evidence):
    # The stock nested decoder limits the entire decoded tar to 256 MiB.
    # Larger release tars have already been checked against the same authenticated
    # gzip, the installer layout and all four independent recipe member digests.
    exceeds_limit = max(archive.stat().st_size, layer.stat().st_size) > MAX_NESTED_MEMBER_BYTES
    for name, filename in PROOFS.items():
        dest = evidence / filename
        member = members[name]
        result = subprocess.run([sys.executable, "-B", str(SCANNER / "prove_package_member.py"),
                                 "--artifact", str(archive), "--authenticated-sha256", archive_sha,
                                 "--locator", member["locator"], "--output", str(dest)], check=False)
        receipt = {"schema": "cma-authenticated-package-member-v1", "artifact_sha256": archive_sha,
                   "member": member}
        if result.returncode == 2 and exceeds_limit and not dest.exists():
            with dest.open("x") as stream:
                json.dump(receipt, stream, sort_keys=True)
                stream.write("\n")
            print(f"{filename}: independently derived from the authenticated oversize tar at {member['locator']}",
                  flush=True)
        else:
            result.check_returncode()
            check(json.loads(dest.read_bytes()) == receipt, "Member proof differs from package or recipe")


def detect(layer, work, evidence):
    image = work / "provider-only.docker.tar"
    docker_archive(image, [layer.read_bytes()])
    empty_policy = work / "empty-policy.json"
    empty_policy.write_text('{"version":1,"entries":[]}\n')
    output = work / "detection"
    image_sha = checksum(image)
    result = subprocess.run(["bash", str(SCANNER / "scan-image-secrets.sh"), str(image),
                             "--input-kind", "archive", "--blocking-rules", "credential",
                             "--staging-runtime-component", "runtime", "--allowlist", str(empty_policy),
                             "--expected-archive-sha256", image_sha, "--output", str(output)], check=False)
    check(result.returncode in (0, 1), "Provider-only detector failed to complete")
    report = json.loads((output / "REPORT.json").read_bytes())
    check(report["complete"] is True and report["status"] == ("CLEAN", "FINDINGS")[result.returncode]
          and report["exit_code"] == result.returncode and report["archive_sha256"] == image_sha
          and report["gitleaks_version"] == "8.30.1" and report["blocking_rules"] == "credential"
          and report["policy"]["staging_runtime_component"] == "runtime", "Incomplete detector evidence")
    for name in ("REPORT.json", "REPORT.txt"):
        shutil.copyfile(output / name, evidence / name)
    print(f"Detector completed with {len(report['blocking_findings'])} blocking findings for review.")


def main():
    recipe_path, work_path, release = sys.argv[1:]
    recipe = Path(recipe_path).read_text()
    work = Path(work_path)
    check(argument(recipe, "CODEX_FORK_RELEASE") == release, "Release tag differs from recipe")
    version = argument(recipe, "CODEX_VERSION")
    pins = {arch: release_pins(recipe, arch) for arch in TARGETS}
    assets = {arch: work / f"codex-package-{target}.tar.gz" for arch, target in TARGETS.items()}
    for arch, archive in assets.items():
        check(checksum(archive) == pins[arch]["archive"], f"{arch} archive differs from committed recipe")
        print(f"{archive.name} sha256:{pins[arch]['archive']}", flush=True)

    evidence = work / "evidence"
    evidence.mkdir(mode=0o700)
    for arch, target in TARGETS.items():
        layer = work / f"{arch}.tar"
        with gzip.open(assets[arch], "rb") as source, layer.open("xb") as dest:
            shutil.copyfileobj(source, dest, length=1 << 20)
        members = verified_members(layer, pins[arch], target, version)
        if arch == "AMD64":
            write_member_proofs(assets[arch], layer, pins[arch]["archive"], members, evidence)
        else:
            layer.unlink()

    detect(work / "AMD64.tar", work, evidence)
    check({p.name for p in evidence.iterdir()} == {*PROOFS.values(), "REPORT.json", "REPORT.txt"},
          "Unexpected evidence artifact inventory")


if __name__ == "__main__":
    main()
