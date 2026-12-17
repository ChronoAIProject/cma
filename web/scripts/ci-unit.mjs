import { spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { availableParallelism, cpus } from 'node:os';
import { join, resolve } from 'node:path';

const criticalTests = [
  'src/auth/context.test.tsx',
  'src/auth/context.refresh-followup.test.tsx',
  'src/auth/context.retry-floor.test.tsx',
  'src/auth/continuity.test.tsx',
  'src/auth/navigationGuard.test.tsx',
  'src/auth/SandboxCredentialSetup.test.tsx',
  'src/agent/transport/load.projections.test.ts',
  'src/agent/transport/projection.commands.test.ts',
  'src/agent/transport/projection.lifecycle.test.tsx',
  'src/agent/transport/projection.recovery.test.tsx',
  'src/agent/transport/projection.replay-matrix.test.tsx',
  'src/agent/transport/projection.timeout.test.tsx',
  'src/agent/transport/projection.timestamps.test.ts',
];

const [mode, shard, ...extra] = process.argv.slice(2);
if (
  extra.length ||
  !((mode === 'shard' && /^[1-4]$/.test(shard)) || (mode === 'coverage' && shard === undefined))
) {
  throw new Error('Expected ci-unit.mjs shard <1–4> or ci-unit.mjs coverage');
}
if (!process.env.RUNNER_TEMP)
  throw new Error('RUNNER_TEMP must identify the report parent directory');
const report = resolve(process.env.RUNNER_TEMP, 'web-unit-report');
mkdirSync(report);

const parallelism = availableParallelism();
const workers = parallelism >= 4 ? 2 : 1;
const environment = {
  node: process.version,
  arch: process.arch,
  cpus: cpus().length,
  availableParallelism: parallelism,
  workers,
  root: process.cwd(),
  revision: process.env.GITHUB_SHA,
  responseCompatEnabled: Boolean(process.env.CMA_RESPONSE_COMPAT_URL),
};
console.log(
  `Node ${environment.node}, ${environment.arch}, ${environment.cpus} CPUs, ${parallelism} available, ${workers} workers`,
);
writeFileSync(join(report, 'environment.json'), JSON.stringify(environment));

function vitest(args, measure = false) {
  const command = [process.execPath, 'node_modules/vitest/vitest.mjs', ...args];
  const timed = measure && process.platform === 'linux';
  const [executable, ...parameters] = timed
    ? ['/usr/bin/time', '-v', '-o', join(report, 'resources.txt'), ...command]
    : command;
  const result = spawnSync(executable, parameters, { stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.signal) throw new Error(`Vitest terminated by ${result.signal}`);
  return result.status;
}

const common = [
  '--pool=forks',
  `--maxWorkers=${workers}`,
  '--reporter=default',
  '--reporter=json',
  `--outputFile.json=${join(report, 'tests.json')}`,
];
if (mode === 'shard') {
  process.exitCode = vitest(
    ['run', `--shard=${shard}/4`, '--coverage.enabled=false', ...common],
    true,
  );
} else {
  // Discover files without collecting test bodies or executing the correctness suite twice.
  writeFileSync(join(report, 'coverage-selection.json'), JSON.stringify(criticalTests));
  const discovery = vitest(['list', '--filesOnly', `--json=${join(report, 'discovery.json')}`]);
  process.exitCode =
    discovery ||
    vitest(
      [
        'run',
        ...common,
        '--coverage.enabled',
        '--coverage.reporter=text-summary',
        '--coverage.reporter=json-summary',
        '--coverage.reporter=json',
        '--coverage.include=src/auth/context.tsx',
        '--coverage.include=src/agent/transport/projection.ts',
        `--coverage.reportsDirectory=${join(report, 'coverage')}`,
        ...criticalTests,
      ],
      true,
    );
}
