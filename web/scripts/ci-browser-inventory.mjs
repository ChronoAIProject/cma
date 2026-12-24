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
  const config = `e2e/${configName}.config.ts`;
  const required = new Map();
  for (const [key, ids] of browserCoordinates(config, { entries: [], browserSuites: suites })) {
    const [, project, spec, title] = JSON.parse(key);
    if (project !== engine || (focus && performanceShard(spec, title) !== focus)) continue;
    required.set(key, ids);
  }
  assert.ok(required.size, `No required cases for ${shard}`);
  return { config, required };
}
