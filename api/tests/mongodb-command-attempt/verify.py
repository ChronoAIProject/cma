#!/usr/bin/env python3
"""Run #1815's candidate against an isolated, disposable loopback replica set."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from urllib.parse import urlsplit
from urllib.request import urlopen


HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
MONGODB = "mongodb-3.9.1"
OTEL = "opentelemetry-0.31.0"
CHECKSUMS = {
    MONGODB: "af84443ae9878f59a6818686f339064479f42cdf293c4c637d8fc9c0a8c5eed6",
    OTEL: "b84bcd6ae87133e903af7ef497404dda70c60d0ea14895fc8a5e6722754fc2a0",
}
V2_CHECKSUM = "99124b61e9d80e431103587448a1af702fae45245065219f7254428fd9a80dd0"
AMBIENT = "OTEL_RUST_INSTRUMENTATION_MONGODB_ENABLED"


def run(args, cwd, **kwargs):
    return subprocess.run(args, cwd=cwd, check=True, **kwargs)


def unpack(root, package):
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    cached = next((cargo_home / "registry/cache").glob(f"*/{package}.crate"), None)
    if cached:
        data = cached.read_bytes()
    else:
        name = package.rsplit("-", 1)[0]
        url = f"https://static.crates.io/crates/{name}/{package}.crate"
        with urlopen(url, timeout=30) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != CHECKSUMS[package]:
        raise ValueError(f"Invalid {package} archive checksum")
    run(["tar", "-xf", "-"], root, input=data)
    return root / package


def patch(root, file):
    run(["git", "apply", "--whitespace=nowarn", str(HERE / file)], root)


def candidate(root):
    driver = unpack(root, MONGODB)
    v2 = HERE / "driver-off-v2.patch"
    if hashlib.sha256(v2.read_bytes()).hexdigest() != V2_CHECKSUM:
        raise ValueError("MongoDB OFF v2 patch checksum changed")
    patch(driver, v2.name)
    patch(driver, "command-attempt.patch")
    return driver


def inject(source, anchors, size):
    text = source.read_text()
    for key, replacement in anchors:
        if text.count(key) != 1:
            raise ValueError(f"Missing or ambiguous instrumentation in {source.name}: {key}")
        text = text.replace(key, replacement, 1)
    text += f"""

/// Build-point counters for the isolated regression binary.
pub mod command_attempt_test_sites {{
    use std::sync::atomic::{{AtomicUsize, Ordering}};
    static COUNTS: [AtomicUsize; {size}] = [const {{ AtomicUsize::new(0) }}; {size}];
    pub(super) fn hit(site: usize) {{ COUNTS[site].fetch_add(1, Ordering::Relaxed); }}
    /// Cumulative counts in instrumentation order.
    pub fn snapshot() -> [usize; {size}] {{
        std::array::from_fn(|site| COUNTS[site].load(Ordering::Relaxed))
    }}
}}
"""
    source.write_text(text)


def instrument(driver, otel, patched):
    def insert(site, anchor, indent):
        return anchor, f"{anchor}\n{indent}command_attempt_test_sites::hit({site});"

    anchor = '        let context = if let Some(TxnSpan(txn_ctx)) ='
    context = [(anchor, '        command_attempt_test_sites::hit(8);\n' + anchor)]
    anchor = '            context: Context::current_with_span(span),'
    context.append((anchor, anchor.replace('Context::current_with_span(span)',
        '{ command_attempt_test_sites::hit(8); Context::current_with_span(span) }')))
    anchor = ('        Some(TxnSpan(Context::current_with_span(span)))' if patched
              else '        TxnSpan(Context::current_with_span(span))')
    context.append((anchor, '        command_attempt_test_sites::hit(8);\n' + anchor))
    if not patched:
        for span in ('OpSpan', 'CmdSpan'):
            anchor = f'            return {span} {{\n                context: Context::current(),'
            context.append((anchor, anchor.replace('Context::current()',
                '{ command_attempt_test_sites::hit(8); Context::current() }')))
        anchor = '            return TxnSpan(Context::current());'
        context.append((anchor, '            command_attempt_test_sites::hit(8);\n' + anchor))
    err_anchor = '    let error = if let Err(error) = result {'
    inject(driver / 'src/otel.rs', [
        insert(0, '    fn tracer(&self) -> BoxedTracer {' if patched else
               '    pub(crate) fn tracer(&self) -> BoxedTracer {', '        '),
        insert(1, 'fn common_attrs(op: &impl OtelInfo) -> Vec<KeyValue> {', '    '),
        insert(2, '    pub(crate) fn new(cmd: &Command) -> Self {', '        '),
        ('            .span_builder("transaction")',
         '            .span_builder({command_attempt_test_sites::hit(3); "transaction"})'),
        insert(4, '        if let Some(lsid) = &cmd.lsid {', '            '),
        insert(5, '        if text_max_len > 0 {', '            '),
        insert(6, '            if let Some(cursor_id) = <Op::Otel as OtelWitness>::output_cursor_id(out) {', '                '),
        insert(7, err_anchor, '        '),
        *context,
    ], 9)
    attach = '        let _guard = this.otel_cx.clone().attach();\n\n        this.inner.poll(task_cx)'
    inject(otel / 'src/context/future_ext.rs', [
        insert(0, '    fn with_context(self, otel_cx: Context) -> WithContext<Self> {', '        '),
        (attach, '        command_attempt_test_sites::hit(1);\n' + attach),
    ], 2)
    lib = otel / 'src/lib.rs'
    with lib.open('a') as output:
        output.write('\n/// Build-point counters for the isolated regression binary.\n'
                     'pub use context::command_attempt_test_sites;\n')
    with (otel / 'src/context.rs').open('a') as output:
        output.write('\npub use future_ext::command_attempt_test_sites;\n')


def verify_driver(root, env, receipts):
    for label in ('baseline', 'candidate'):
        directory = root / label
        directory.mkdir()
        patched = label == 'candidate'
        driver = candidate(directory) if patched else unpack(directory, MONGODB)
        otel = unpack(directory, OTEL)
        instrument(driver, otel, patched)
        probe = directory / 'src'
        probe.mkdir()
        shutil.copyfile(HERE / 'probe.rs', probe / 'main.rs')
        (directory / 'Cargo.toml').write_text(f'''[package]
name = "mongodb-command-attempt-probe"
version = "0.0.0"
edition = "2024"
publish = false

[features]
candidate = []

[dependencies]
mongodb = {{ path = "{driver.name}", default-features = false, features = ["bson-3", "compat-3-3-0", "rustls-tls", "dns-resolver", "opentelemetry"] }}
opentelemetry = {{ version = "=0.31.0", default-features = false, features = ["trace"] }}
serde_json = "=1.0.154"
tokio = {{ version = "=1.53.3", features = ["macros", "rt-multi-thread", "sync", "time"] }}

[patch.crates-io]
opentelemetry = {{ path = "{otel.name}" }}
''')
        shutil.copyfile(REPO / 'api/Cargo.lock', directory / 'Cargo.lock')
        features = ['--features', 'candidate'] if patched else []
        run(['cargo', 'build', *features], directory, env=env)
        run(['cargo', 'clippy', '--locked', *features, '--', '-D', 'warnings'], directory, env=env)
        binary = Path(env['CARGO_TARGET_DIR']) / 'debug/mongodb-command-attempt-probe'
        for mode, ambient in [('off', 'true'), ('on', 'false'),
                              ('fallback-off', 'false'), ('fallback-on', 'true')]:
            report = receipts / f'{label}-{mode}.json'
            result = subprocess.run([str(binary), mode, str(report)], cwd=directory,
                                    env={**env, AMBIENT: ambient}, timeout=105,
                                    capture_output=True, text=True)
            output = result.stdout + result.stderr
            (receipts / f'{label}-{mode}.log').write_text(output)
            if not patched and mode.endswith('off'):
                if result.returncode != 101 or 'OFF tracing driver sites must all be zero' not in output:
                    raise RuntimeError(f'Unexpected baseline control result: {output}')
            elif result.returncode:
                raise RuntimeError(f'Unexpected probe failure: {output}')
            if not json.loads(report.read_text())['matrix_complete']:
                raise RuntimeError('The real database matrix did not complete')
            print(f'{label} {mode}: expected exit {result.returncode}', flush=True)


def verify_cma(root, env, receipts):
    with subprocess.Popen(['git', 'archive', 'HEAD'], stdout=subprocess.PIPE, cwd=REPO) as archive:
        run(['tar', '-xf', '-'], root, stdin=archive.stdout)
        if archive.wait():
            raise RuntimeError('Unable to archive CMA sources')
    patch(root, 'cma.patch')
    driver = candidate(root)
    api = root / 'api'
    with (api / 'Cargo.toml').open('a') as manifest:
        manifest.write(f'\n[patch.crates-io]\nmongodb = {{ path = "../{driver.name}" }}\n')
    checks = {
        'format': ['fmt', '--all', '--check'],
        'diagnostics': ['test', '-p', 'cma', '--bin', 'cma', 'store::mongo_diagnostics::'],
        'clippy': ['clippy', '--locked', '-p', 'cma', '--all-targets', '--all-features',
                   '--', '-D', 'warnings'],
    }
    for suite in ('application_modes_count_command_attempts_independently_of_checkouts',
                  'metadata_only_command_counts_match_real_quiet_and_text_transactions',
                  'off_command_observer_isolates_scopes_and_counts_inherited_work_after_cancel'):
        checks[suite] = ['test', '--locked', '-p', 'cma', '--bin', 'cma', suite,
                         '--', '--ignored']
    for name, command in checks.items():
        with (receipts / f'{name}.log').open('w') as output:
            run(['cargo', *command], api, env={**env, AMBIENT: 'true'},
                stdout=output, stderr=subprocess.STDOUT)
        print(f'{name}: passed', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('suite', choices=('driver', 'cma'))
    parser.add_argument('receipts', type=Path)
    args = parser.parse_args()
    uri = os.environ['CHRONO_TEST_MONGODB_URI']
    if not re.fullmatch(r'mongodb://127[.]0[.]0[.]1:[0-9]+/\?directConnection=true&replicaSet=[A-Za-z0-9_-]+', uri):
        parser.error('CHRONO_TEST_MONGODB_URI must name a disposable direct loopback replica set')
    if not 0 < urlsplit(uri).port < 65536:
        parser.error('Invalid fixture port')
    args.receipts.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(prefix='mongodb-command-attempt-') as temp:
        root = Path(temp)
        env = {
            **os.environ,
            'CARGO_TARGET_DIR': str(root / 'target'),
            'CARGO_INCREMENTAL': '0',
            'CARGO_PROFILE_DEV_DEBUG': '0',
            'CARGO_PROFILE_TEST_DEBUG': '0',
            'RUST_MIN_STACK': '33554432',
        }
        if args.suite == 'driver':
            verify_driver(root, env, args.receipts.resolve())
        else:
            verify_cma(root, env, args.receipts.resolve())


if __name__ == '__main__':
    main()
