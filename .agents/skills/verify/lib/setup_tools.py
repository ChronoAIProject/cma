"""Install and verify the tools inside the current checkout."""

import fcntl
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import NamedTemporaryFile, TemporaryDirectory
import tomllib

from refusals import require
from tool_pins import DATA, HOST, RUST, VERSION, pin_id


def run(*args):
    print("+", *args, flush=True)
    subprocess.run(args, check=True, timeout=900)


def cargo(*args):
    run(os.environ.get("CARGO", "cargo"), *args)


def check(expected, *args, exit_status=0):
    process = subprocess.run(args, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30)
    output = process.stdout
    require(process.returncode == exit_status and re.search(rf"(?<![\w.]){re.escape(expected)}(?![\w.])", output), "TOOL-PIN",
            f"Expected {expected} from {args[0]}")
    print(output.splitlines()[0] if args[-1] == "--version" else expected)


def download(cache, release, digest):
    file = cache / release.rsplit("/", 1)[1]
    if not file.is_file():
        part = file.with_suffix(".part")
        run("curl", "-q", "--proto", "=https", "--proto-redir", "=https", "-fsSL", "--retry", "3",
            "--connect-timeout", "20", "--max-time", "600", "-o", part, f"https://github.com/{release}")
        with part.open("rb") as source:
            require(hashlib.file_digest(source, "sha256").hexdigest() == digest, "TOOL-PIN",
                    f"SHA-256 mismatch for {file.name}")
        part.replace(file)
    with file.open("rb") as source:
        require(hashlib.file_digest(source, "sha256").hexdigest() == digest, "TOOL-PIN",
                f"SHA-256 mismatch for cached {file.name}")
    print(f"SHA-256 OK {digest} {file.name}", flush=True)
    return file


def unpack(file, target, member, root):
    with TemporaryDirectory(dir=root) as temp:
        if file.suffix == ".zip":
            run("unzip", "-q", file, "-d", temp)
        else:
            run("tar", "-xzf", file, "-C", temp)
        source, = Path(temp).rglob(member)
        if source.is_dir() and target.exists():
            shutil.rmtree(target)
        source.replace(target)


def rust(bootstrap, bin_dir):
    binary = bin_dir / "rustup"
    if not binary.exists() or not bootstrap.samefile(binary):
        shutil.copy2(bootstrap, binary)
    for exe in ("cargo", "rustc", "rustdoc", "rustfmt", "cargo-fmt", "cargo-clippy",
                "clippy-driver", "rust-analyzer"):
        proxy = bin_dir / exe
        proxy.unlink(missing_ok=True)
        proxy.symlink_to("rustup")
    for name, version in RUST.items():
        extra = [arg for part in DATA["rust"][name]["components"] for arg in ("--component", part)]
        run("rustup", "toolchain", "install", version, "--profile", "minimal", "--no-self-update", *extra)
        run("rustc", "+" + version, "--version")
    run("clippy-driver", "+" + RUST["workspace"], "--version")
    run("rustfmt", "+" + RUST["workspace"], "--version")
    run("rust-analyzer", "+" + RUST["nightly"], "--version")


def binaries(root, bin_dir, cache):
    files = {tool: download(cache, *record)
             for tool, record in (DATA["artifacts"][HOST] | DATA["artifacts"]["common"]).items()}
    unpack(files["verus"], root / "verus", "verus-" + HOST, root)
    check(VERSION["verus"], root / "verus/verus", "--version")
    check(VERSION["z3"], root / "verus/z3", "--version")
    for tool in ("nextest", "semver-checks", "deny", "mutants"):
        if tool in files:
            name = "cargo-" + tool
            unpack(files[tool], bin_dir / name, name, root)
    unpack(files["java"], root / "jre", "jdk-" + VERSION["java"] + "-jre", root)
    java = bin_dir / "java"
    java.unlink(missing_ok=True)
    java.symlink_to(os.path.relpath(next((root / "jre").rglob("bin/java")), bin_dir))
    check(VERSION["java"].split("+")[0], java, "-version")
    check(VERSION["tlc"], java, "-cp", files["tlc"], "tlc2.TLC", "-help", exit_status=1)


def verify_installed(checkout):
    root = checkout.tools.resolve()
    ready = root / "setup-complete"
    require(ready.is_file() and ready.read_text(encoding="utf-8").strip() == pin_id(), "TOOL-PIN",
            "The referenced installation must match the current tool pins")
    for name in ("bin/rustup", "bin/cargo", "bin/rustc", "bin/rustdoc", "bin/rustfmt", "bin/cargo-fmt",
                 "bin/cargo-clippy", "bin/clippy-driver", "bin/rust-analyzer", "bin/cargo-nextest",
                 "bin/cargo-mutants", "bin/cargo-public-api", "bin/cargo-semver-checks", "bin/cargo-deny",
                 "bin/java", "verus/verus", "verus/z3"):
        command = root / name
        require(command.is_file() and os.access(command, os.X_OK), "TOOL-PIN",
                f"Missing or non-executable setup tool {name}")
    require((root / "bin/java").resolve().is_relative_to(root / "jre"), "TOOL-PIN",
            "The Java launcher must resolve inside the referenced installation")
    release, digest = DATA["artifacts"]["common"]["tlc"]
    jar = root / "downloads" / release.rsplit("/", 1)[1]
    require(jar.is_file(), "TOOL-PIN", f"Missing setup artifact {jar.name}")
    with jar.open("rb") as source:
        require(hashlib.file_digest(source, "sha256").hexdigest() == digest, "TOOL-PIN",
                f"SHA-256 mismatch for cached {jar.name}")
    return True


def install(checkout):
    require(HOST, "TOOL-PIN", "Setup supports native macOS arm64 and Linux x86-64")
    for command in ("curl", "git", "tar", "unzip", "cc", "rustup"):
        require(shutil.which(command), "TOOL-PIN", f"Install {command} before setup")
    bootstrap = Path(shutil.which("rustup"))
    manifest = checkout.api / "rust-toolchain.toml"
    if manifest.is_file():
        toolchain = tomllib.loads(manifest.read_text(encoding="utf-8"))["toolchain"]
        require(toolchain["channel"] == RUST["workspace"] and
                set(toolchain["components"]) == set(DATA["rust"]["workspace"]["components"]),
                "TOOL-PIN", "The workspace Rust pin differs from the setup pins")
    root = checkout.tools
    if root.is_symlink():
        verify_installed(checkout)
        with checkout.activated(installed=True):
            cargo("+" + RUST["workspace"], "fetch", "--locked")
        print("Pinned CMA tools are ready.")
        return
    bin_dir, cache = root / "bin", root / "downloads"
    for directory in (bin_dir, cache):
        directory.mkdir(exist_ok=True, parents=True)
    ready = root / "setup-complete"
    with (root / "setup.lock").open("w", encoding="utf-8") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        ready.unlink(missing_ok=True)
        with checkout.activated(installed=True):
            rust(bootstrap, bin_dir)
            binaries(root, bin_dir, cache)
            for tool in DATA["rust_builds"][HOST]:
                cargo("+" + RUST["proof"], "install", "--locked", "--root", root,
                      "--version", "=" + VERSION[tool], "cargo-" + tool)
            for tool in ("nextest", "mutants", "public-api", "semver-checks", "deny"):
                args = (tool, "--version") if tool in {"nextest", "mutants"} else ("--version",)
                check(VERSION[tool], bin_dir / ("cargo-" + tool), *args)
            cargo("+" + RUST["workspace"], "fetch", "--locked")
            ci = checkout.root / ".github/cma-ci/Cargo.toml"
            if ci.is_file():
                cargo("+" + RUST["workspace"], "fetch", "--locked", "--manifest-path", ci)
        with NamedTemporaryFile(dir=root, mode="w", delete=False, encoding="utf-8") as file:
            file.write(pin_id() + "\n")
        Path(file.name).replace(ready)
    print("Pinned CMA tools are ready.")
