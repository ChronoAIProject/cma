"""Verify the release writer on five historical sources in a run-owned tag namespace."""
import os
import sys
from pathlib import Path

from staging_cd_reservations import REMOTE, Reservations


def probe(mode, targets, namespace, git, attempted):
    def remote(ref):
        result = git("ls-remote", "--refs", REMOTE, ref)
        result.check_returncode()
        return result.stdout.strip()

    failures = 0
    if mode == "create":
        if remote(namespace + "*"):
            raise ValueError("Diagnostic namespace is occupied")
        attempted.touch(exist_ok=False)
    elif not attempted.is_file():
        return 0
    created_or_uncertain = set(attempted.read_text().splitlines())
    for index, oid in enumerate(targets, 1):
        ref = namespace + str(index)
        expected = f"{oid}\t{ref}"
        if mode == "create":
            # The empty lease requires absence even if a different creator raced the preflight.
            with attempted.open("a") as ledger:
                ledger.write(ref + "\n")
            pushed = git("push", "--porcelain", f"--force-with-lease={ref}:", REMOTE, f"{oid}:{ref}")
            ok = pushed.returncode == 0 and remote(ref) == expected
        else:
            if ref not in created_or_uncertain:
                continue
            current = remote(ref)
            if not current:
                continue
            ok = current == expected and git("push", "--porcelain", f"--force-with-lease={ref}:{oid}",
                                              REMOTE, ":" + ref).returncode == 0
        print(f"{mode} {ref} {oid} {'PASS' if ok else 'FAIL'}", flush=True)
        failures += not ok
    if mode == "cleanup" and remote(namespace + "*"):
        raise ValueError("Diagnostic tags remain")
    return int(bool(failures))


if __name__ == "__main__":
    mode, = sys.argv[1:]
    if mode not in {"create", "cleanup"}:
        raise ValueError("Unknown probe operation")
    targets = (Path(os.environ["RUNNER_TEMP"]) / "tag-targets").read_text().splitlines()
    namespace = f"refs/tags/diag-wfcheck/{int(os.environ['GITHUB_RUN_ID'])}-{int(os.environ['GITHUB_RUN_ATTEMPT'])}/"
    store = Reservations(None, os.environ["CD_TAG_PUSH_TOKEN"], Path.cwd(), read_token=os.environ["GH_TOKEN"])
    attempted = Path(os.environ["RUNNER_TEMP"]) / "tag-probe-attempted"
    raise SystemExit(probe(mode, targets, namespace, store.command, attempted))
