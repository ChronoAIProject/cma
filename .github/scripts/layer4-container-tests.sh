#!/usr/bin/env bash
# Run the prebuilt Layer 4 test binary in its own Linux process namespace.
set -euo pipefail

if (( $# < 4 )); then
    echo "Usage: $0 IMAGE SOURCE_DIRECTORY TEST_BINARY BINARY_SHA256 [EXACT_SELECTOR ...]" >&2
    exit 64
fi

image=$1
source_dir=$(CDPATH='' cd -- "$2" && pwd -P)
test_binary=$(CDPATH='' cd -- "$(dirname -- "$3")" && pwd -P)/$(basename -- "$3")
binary_sha=$4
shift 4

if [[ ! $image =~ ^(sha256:|ghcr\.io/[^@]+@sha256:)[0-9a-f]{64}$ ||
      ! $binary_sha =~ ^[0-9a-f]{64}$ ||
      ! -f $source_dir/api/crates/layer4-runtime/Cargo.toml ||
      ! -f $test_binary || ! -x $test_binary ]]; then
    echo "Expected a pinned fixture image, source checkout, executable test binary and SHA-256." >&2
    exit 64
fi
requested=
for selector in "$@"; do
    if [[ ! $selector =~ ^[a-zA-Z0-9_]+(::[a-zA-Z0-9_]+)+$ ]]; then
        printf 'Invalid exact selector: %s\n' "$selector" >&2
        exit 64
    fi
    if [[ " $requested " == *" $selector "* ]]; then
        printf 'Duplicate exact selector: %s\n' "$selector" >&2
        exit 64
    fi
    requested="${requested:+$requested }$selector"
done

# The test process needs the same namespace-wide view as a real supervisor.
# Start a fresh container so an unrelated init or docker exec process cannot
# appear in the census. Exec preserves PID 1 after fixture validation.
fixture_command=(docker run --rm --pull=never --init=false --user 10001:10001 \
    --mount "type=bind,source=$source_dir,target=/source,readonly" \
    --mount "type=bind,source=$test_binary,target=/fixture/test-bin,readonly" \
    --tmpfs /tmp:rw,exec,nosuid,nodev,mode=1777 --shm-size 512m \
    --workdir /source/api/crates/layer4-runtime \
    --env HOME=/tmp/cma-test-home --env TMPDIR=/tmp \
    --entrypoint /bin/sh "$image" -ec '
        if [ "$$" -ne 1 ] || [ "$(id -u)" -ne 10001 ] || [ "$(id -g)" -ne 10001 ]; then
            echo "Layer 4 tests require a private PID namespace and fixture UID/GID 10001." >&2
            exit 1
        fi
        case "$(ps --version)" in
            *procps-ng*) ;;
            *) echo "The pinned fixture image must provide procps-ng ps." >&2; exit 1 ;;
        esac
        binary_sha=$1
        shift
        printf "%s  /fixture/test-bin\n" "$binary_sha" | sha256sum -c -
        mkdir -m 700 "$HOME"
        unset RUST_MIN_STACK RUST_TEST_NOCAPTURE
        printf "Layer 4 fixture PID=%s UID=10001 GID=10001 binary_sha256=%s RUST_MIN_STACK=unset\n" "$$" "$binary_sha"
        exec /fixture/test-bin --test-threads=1 --format=pretty --color=never --exact "$@"
    ' layer4-container-tests "$binary_sha" "$@")

if (( $# == 0 )); then
    exec "${fixture_command[@]}"
fi

# libtest succeeds when an exact filter matches zero tests. Require a terminal
# PASS for every requested name and a successful summary for the same census.
if "${fixture_command[@]}" | awk -v requested="$requested" '
    function reject(message) {
        print message > "/dev/stderr"
        failed = 1
    }
    BEGIN {
        count = split(requested, selectors, " ")
        for (i = 1; i <= count; ++i) {
            expected[selectors[i]] = 1
        }
    }
    { print }
    /^test [^[:space:]]+ [.][.][.] / {
        name = $2
        if (!(name in expected) || summaries) {
            reject("Unexpected libtest result: " $0)
        } else if (++results[name] != 1) {
            reject("Duplicate libtest result for " name)
        } else if ($0 != "test " name " ... ok") {
            reject("Expected a passing libtest result for " name)
        }
    }
    /^test result: / {
        ++summaries
        if ($0 !~ /^test result: ok[.] [0-9]+ passed; 0 failed; 0 ignored; 0 measured;/ || $4 != count) {
            reject("Unexpected libtest summary for " count " requested selectors")
        }
    }
    END {
        for (i = 1; i <= count; ++i) {
            name = selectors[i]
            if (!results[name]) {
                reject("Missing libtest result for " name)
            }
        }
        if (summaries != 1) {
            reject("Expected exactly one libtest summary, saw " (summaries + 0))
        }
        exit (failed ? 1 : 0)
    }
'; then
    exit 0
else
    status=("${PIPESTATUS[@]}")
    if (( status[0] != 0 )); then
        exit "${status[0]}"
    fi
    exit "${status[1]}"
fi
