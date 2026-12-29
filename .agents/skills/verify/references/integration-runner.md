# Isolated integration test launcher

The `verify` skill runs integration packages under
`api/tests/integration/` through the executable named by
`CMA_INTEGRATION_TEST_RUNNER`. To preserve the trust boundary between the
candidate checkout and its fixture supervisor, the executable must live outside
the candidate checkout.

The skill ships a self-contained standard-library launcher at
[integration-runner](../integration-runner). It has no third-party Python
dependencies and reads no helper scripts from the checkout.

## Install outside the checkout

Review the launcher in a trusted copy of the repository, then install it to a
directory outside the candidate checkout:

```text
mkdir -p "$HOME/.local/bin"
install -m 0755 .agents/skills/verify/integration-runner \
  "$HOME/.local/bin/cma-integration-runner"
```

Point `CMA_INTEGRATION_TEST_RUNNER` at the installed path when running checks.

## Prerequisites

The launcher rejects missing prerequisites before running tests and never uses
ambient database URIs, staging endpoints, or developer credentials.

- **Python**: `python3` on `PATH` (Python 3.9 or later; the skill launcher
  itself uses Python 3.11.4 or later). In a restricted caller where the skill
  already uses its setup-installed Python, add that interpreter's directory
  (`api/target/openchrono/tools/python/bin`) to `PATH` if needed.
  Confirm the check environment resolves a supported `python3` interpreter.
- **Disposable MongoDB backend** (choose one):
  - **Docker (default, `CMA_INTEGRATION_MONGO_BACKEND=docker`)**: a local
    Docker daemon and the pre-pulled digest-pinned MongoDB image matching the
    repository's contract scripts. The launcher never pulls the image during
    a check:

```text
docker pull mongo:8.0.13@sha256:cf340b1e5283843c63eb12999922f20c463ae31285f746d30f05dcc21cd1d47c
```

    If Docker uses a non-default local Unix socket (such as Colima, OrbStack,
    Docker Desktop, or rootless Docker), pass it explicitly with
    `CMA_INTEGRATION_DOCKER_HOST=unix:///absolute/path/to/docker.sock`.
    Non-`unix://` hosts are refused.
  - **Local MongoDB (`CMA_INTEGRATION_MONGO_BACKEND=mongod`)**: MongoDB Server
    (`mongod` 8.x) and MongoDB Shell (`mongosh`) on `PATH`, or named explicitly
    by `CMA_INTEGRATION_MONGOD` and `CMA_INTEGRATION_MONGOSH`.
- **Optional browser and web UI inputs** (only for suites that run browser
  journeys):
  - `node` and `npm` on `PATH`.
  - Installed Playwright dependencies and a built `web/` bundle:

```text
(cd web && npm ci && npm run build)
```

  - An explicit local Chromium or Chrome executable named by
    `CMA_INTEGRATION_BROWSER` (for example, the lockfile-pinned Chromium
    executable installed by Playwright).

## Explicit test inputs

The skill forwards only pinned Cargo/nextest tool settings and the explicit
configuration variables below to the launcher. The launcher strips all
`CMA_INTEGRATION_*` and ambient variables before executing Cargo and tests.
The skill's separate workspace checks and ordinary product tests use the
caller's tool environment. Start the check with only the inputs those steps
need as well.

| Variable | Default | Purpose |
|---|---|---|
| `CMA_INTEGRATION_MONGO_BACKEND` | `docker` | `docker` or `mongod` for the disposable authenticated loopback replica set. |
| `CMA_INTEGRATION_MONGO_IMAGE` | Pinned `mongo:8.0.13@sha256:...` | Digest-pinned MongoDB image for `docker` mode. Unpinned tags are refused. |
| `CMA_INTEGRATION_MONGO_TIMEOUT` | `60` | Readiness timeout in seconds (`1..600`). |
| `CMA_INTEGRATION_DOCKER` | `docker` on `PATH` | Explicit absolute path to the `docker` executable. |
| `CMA_INTEGRATION_DOCKER_HOST` | Docker default socket | Explicit local `unix://` socket passed only to the `docker` CLI, never to tests. |
| `CMA_INTEGRATION_MONGOD` | `mongod` on `PATH` | Explicit absolute path to `mongod` (`mongod` mode). |
| `CMA_INTEGRATION_MONGOSH` | `mongosh` on `PATH` | Explicit absolute path to `mongosh` (`mongod` mode). |
| `CMA_INTEGRATION_BROWSER` | Unset | Explicit absolute path to a Chromium/Chrome executable. Exports `CMA_E2E_BROWSER_PATH`, `CHROME_PATH`, and an ephemeral loopback `CMA_BOT_BROWSER_PORT`. |
| `CMA_INTEGRATION_WEB_DIR` | Unset | Absolute path to the candidate checkout's prepared `web/`. Validates `dist/index.html`, Playwright CLI, `node`, `npm`, and requires `CMA_INTEGRATION_BROWSER`. |
| `CMA_INTEGRATION_BUILD_BINS` | Unset | Comma-separated `[ENV=]package:binary[:feat1+feat2]` list built with the pinned Cargo before `nextest run`. If `ENV` is present, it receives the executable path reported by that build. |
| `CMA_INTEGRATION_TEST_BINS` | Unset | Comma-separated `ENV=/absolute/path/to/executable` pairs validated and exported to tests. Reserved tool, isolation, and database variables cannot be overridden. |

## Running the cross-service suite through the skill

From the candidate checkout root, use a pre-pulled pinned MongoDB image, the
candidate's built `web/`, and a local Chromium binary. The suite runs its browser
tests from the checkout used to compile it. Web assets must resolve within that
checkout. Runs that prepare web fixtures or build helper binaries require fresh
nextest source selection and refuse nextest archive and metadata reuse options.

After each successful helper build, the launcher requires exactly one executable
artifact for the requested binary. It uses the same Cargo executable and
workspace to run `cargo pkgid --locked <package>`, preserving manifest,
configuration, offline and frozen options. The artifact's full `package_id`
must match the single ID printed by Cargo. A missing, ambiguous or mismatched
result stops the run before MongoDB starts.

Use distinct binary names when building helpers from different packages or
with different feature sets. Cargo can write both builds to the same executable
path, even when each build reports the right package ID. The launcher rejects
that collision before starting MongoDB. Two environment variables may name the
same helper with the same features.

Set `helper_env` to the variable read by the suite, `helper_package` to its
Cargo package, `helper_binary` to its binary target and `helper_features` to
the requested features.

```text
CMA_INTEGRATION_TEST_RUNNER="$HOME/.local/bin/cma-integration-runner" \
CMA_INTEGRATION_BROWSER="/absolute/path/to/chrome-or-chromium" \
CMA_INTEGRATION_WEB_DIR="$PWD/web" \
CMA_INTEGRATION_BUILD_BINS="${helper_env}=${helper_package}:${helper_binary}:${helper_features}" \
.agents/skills/verify/verify check --base "$base" --json
```

With local `mongod` and `mongosh` instead of Docker, add:

```text
CMA_INTEGRATION_MONGO_BACKEND=mongod \
CMA_INTEGRATION_MONGOD="/absolute/path/to/mongod" \
CMA_INTEGRATION_MONGOSH="/absolute/path/to/mongosh"
```

## Isolated environment contract

For every `nextest list` and `nextest run` invocation, the launcher:

- Constructs a minimal child environment from scratch (never inheriting ambient
  `HOME`, `DOCKER_*`, cloud credentials, or caller MongoDB URIs).
- Creates a private `0700` temporary root and sets `HOME`, `CFFIXED_USER_HOME`,
  `TMPDIR`, `MAC_CHROMIUM_TMPDIR`, `XDG_*`, `npm_config_cache`,
  `PLAYWRIGHT_BROWSERS_PATH`, `PLAYWRIGHT_NO_COPY_PROMPT=1`, and `CI=1`.
- On `nextest list`, validates prerequisites and runs the supplied listing
  command unchanged without starting MongoDB or building helper binaries.
- On `nextest run`, builds any declared `CMA_INTEGRATION_BUILD_BINS`, starts a
  fresh single-node authenticated loopback MongoDB replica set with
  `enableTestCommands=1` and per-run synthetic credentials, exports
  `CHRONO_TEST_MONGODB_URI`, `CHRONO_TEST_MONGODB_FAILPOINT_URI`, and
  `CMA_AUTHENTICATED_TEST_MONGODB_URI` pointing only to `127.0.0.1:<port>`,
  executes the supplied command unchanged, scrubs per-run secrets from output
  streams, and tears down the service and temporary state on completion,
  failure, or `SIGTERM`/`SIGINT`.
- Emits launcher and helper build diagnostics on `stderr`, keeping `stdout`
  strictly for nextest's structured JSON/JSONL output. Exit code `125`
  reports unverified fixture cleanup or incomplete output from a child that
  otherwise exited successfully.

## Limitations

- **No OS kernel network or filesystem sandbox**: the portable launcher isolates
  process environments, private home/temporary directories, and loopback-only
  fixtures across Linux x86-64 and macOS arm64 without macOS-only
  `sandbox-exec` or privileged Linux namespaces. Run untrusted checkouts in a
  container, VM, or OS sandbox that restricts test processes to disposable
  files and approved loopback endpoints. Keep host profiles and Docker
  sockets inaccessible to test processes. Use the local `mongod` backend if
  the sandbox cannot give the supervisor access to a private Docker daemon.
  Use an outer process supervisor for children that create their own process
  groups.
- **External prerequisites**: MongoDB (`docker` + pinned image or local
  `mongod` + `mongosh`), Node.js/npm, built `web/` assets, and a local browser
  executable are not installed by `verify setup`.
- **Host resource supervision**: memory watchdogs, disk-free floors, and outer
  build-slot serialization remain outside the launcher (Docker mode caps the
  MongoDB container itself at 2 GiB memory, 2 CPUs, 256 PIDs, and 1 GiB
  `/data/db` tmpfs).
- The skill allows up to 3,600 seconds for listing when a cold build is needed
  and 900 seconds for a test run. On timeout, SIGTERM, or SIGINT, it sends the
  launcher `SIGTERM` and gives it up to 90 seconds for cleanup before forcing
  termination. A timeout fails even when the launcher exits successfully.
  An abrupt `SIGKILL` bypasses cleanup handlers. In Docker mode, containers
  are named `cma-it-mongo-<id>` with label
  `dev.chrono.cma.integration-runner=<id>` so any leftover container can be
  identified and removed.
