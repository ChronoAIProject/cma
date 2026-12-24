import assert from 'node:assert/strict';
import { browserCoordinates } from './ui-contracts/inventory.mjs';
import suites from './ci-browser-inventory.json' with { type: 'json' };

const engines = ['chromium', 'firefox', 'webkit'];
const ordinary = {
  'html-chromium': ['html-preview', 'chromium'],
  'html-webkit': ['html-preview', 'webkit'],
  outbound: ['channel-outbound', ''],
  'deliverable-preview': ['deliverable-preview', ''],
  'answer-deliverables': ['answer-deliverables', ''],
  'stop-latency': ['stop-latency', ''],
  'recovery-manual': ['replica-recovery', 'manual'],
  'recovery-automatic': ['replica-recovery', 'automatic'],
};
// One serial run reached its time limit before its last cases. Each shard owns whole spec files.
const lifecycle = {
  'lifecycle-deletion': [
    'agent-stop-deletion',
    'delete-agent-navigation',
    'resource-lifecycle-deletion',
  ],
  'lifecycle-navigation': [
    'dialog-focus',
    'environment-tree-controls',
    'files-batch-status',
    'home-navigation-simplification',
    'resource-lifecycle-shell',
    'retired-agent',
  ],
  'lifecycle-status': [
    'parked-runtime-status',
    'parked-task-deletion',
    'paused-agent-delete-guidance',
    'resource-cpu-label',
    'resource-lifecycle-creation',
    'resource-lifecycle-history',
    'resource-lifecycle-overview',
    'resource-lifecycle-progress',
  ],
};
const readiness = 'twelve-Agent idle tree after management=false|readiness, idle and visibility';
const composer = 'twelve-Agent idle tree after management=true|slow composer refresh';
export const focusArgs = {
  '': [],
  readiness: ['--grep', readiness],
  composer: ['--grep', composer],
  other: ['--grep-invert', readiness + '|' + composer],
};

export const browserShards = Object.freeze({
  ...ordinary,
  ...Object.fromEntries(
    Object.entries(lifecycle).map(([shard, specs]) => [
      shard,
      ['resource-lifecycle', 'chromium', specs],
    ]),
  ),
  ...Object.fromEntries(
    engines.flatMap((engine) => [
      [`opening-${engine}`, ['agent-open', engine]],
      [`polling-${engine}`, ['ui-performance', engine, 'polling']],
      ...['readiness', 'composer', 'other'].map((focus) => [
        `performance-${engine}-${focus}`,
        ['ui-performance', engine, focus],
      ]),
    ]),
  ),
});

function performanceShard(spec, title) {
  if (spec === 'e2e/hierarchy-polling.check.ts') return 'polling';
  if (new RegExp(readiness).test(title)) return 'readiness';
  if (new RegExp(composer).test(title)) return 'composer';
  return 'other';
}

export function browserShardCases(shard) {
  assert.ok(Object.hasOwn(browserShards, shard), 'Unknown required browser shard');
  const [configName, engine, focus] = browserShards[shard];
  const owns = (spec, title) =>
    Array.isArray(focus)
      ? focus.some((name) => spec === `e2e/${name}.check.ts`)
      : !focus || performanceShard(spec, title) === focus;
  const config = `e2e/${configName}.config.ts`;
  const required = new Map();
  for (const [key, ids] of browserCoordinates(config, { entries: [], browserSuites: suites })) {
    const [, project, spec, title] = JSON.parse(key);
    if (project !== engine || !owns(spec, title)) continue;
    required.set(key, ids);
  }
  assert.ok(required.size, `No required cases for ${shard}`);
  return { config, required };
}
