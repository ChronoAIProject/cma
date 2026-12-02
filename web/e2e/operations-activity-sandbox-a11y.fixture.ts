import type { Page } from '@playwright/test';
import type { ActivitySummary, UsageMetricRow } from '@cma/client';
import { metricRow } from '../src/usage/metrics/fixtures.test-support';
import { filterOwners } from './usage-filter-options.fixture';

export async function chromiumAXTree(page: Page) {
  const cdp = await page.context().newCDPSession(page);
  try {
    const { nodes } = await cdp.send('Accessibility.getFullAXTree');
    return nodes.filter((node) => !node.ignored);
  } finally {
    await cdp.detach();
  }
}

function axProperty(
  node: { properties?: ReadonlyArray<{ name: string; value: { value?: unknown } }> },
  name: string,
): unknown {
  return node.properties?.find((property) => property.name === name)?.value?.value;
}

export function axStatusTexts(
  nodes: ReadonlyArray<{
    nodeId: string;
    role?: { value?: unknown };
    name?: { value?: unknown };
    childIds?: readonly string[];
    properties?: ReadonlyArray<{ name: string; value: { value?: unknown } }>;
  }>,
) {
  const byId = new Map(nodes.map((node) => [node.nodeId, node]));
  const collectText = (id: string): string => {
    const node = byId.get(id);
    if (!node) return '';
    if (node.role?.value === 'StaticText') return String(node.name?.value ?? '');
    return (node.childIds ?? []).map(collectText).join('');
  };
  return nodes
    .filter((node) => node.role?.value === 'status')
    .map((node) => ({
      live: axProperty(node, 'live'),
      atomic: axProperty(node, 'atomic'),
      text: (
        String(node.name?.value ?? '') || (node.childIds ?? []).map(collectText).join('')
      ).trim(),
    }));
}

export const activityPageOne: readonly ActivitySummary[] = [
  {
    id: 'act-a11y-1',
    at: '2026-11-30T10:00:00.000Z',
    actor: 'operator-1',
    actor_name: 'Morgan Park',
    channel: 'web',
    action: 'update',
    target: { kind: 'resource', id: 'sbx-1' },
    outcome: { status: 'succeeded' },
    http_status: 200,
    request_id: 'req-a11y-1',
  },
  {
    id: 'act-a11y-2',
    at: '2026-11-30T09:55:00.000Z',
    actor: 'operator-2',
    actor_name: 'Alex Chen',
    channel: 'web',
    action: 'delete',
    target: { kind: 'resource', id: 'sbx-2' },
    outcome: { status: 'succeeded' },
    http_status: 200,
    request_id: 'req-a11y-2',
  },
];

export const activityPageTwo: readonly ActivitySummary[] = [
  {
    id: 'act-a11y-3',
    at: '2026-11-30T09:50:00.000Z',
    actor: 'operator-1',
    actor_name: 'Morgan Park',
    channel: 'api',
    action: 'configure',
    target: { kind: 'resource', id: 'settings' },
    outcome: { status: 'succeeded' },
    http_status: 200,
    request_id: 'req-a11y-3',
  },
];

export const sandboxPageOne: readonly UsageMetricRow[] = [
  {
    ...metricRow,
    sandbox_id: 'sbx_00000000000000001111aaaa',
    name: 'Research Sandbox',
    owner: { subject: filterOwners[0]!.value, display_name: 'Alex Chen' },
    agent_count: 1,
    allocated_period: { ...metricRow.allocated_period, complete: false, unknown_seconds: 3600 },
  },
  {
    ...metricRow,
    sandbox_id: 'sbx_00000000000000002222bbbb',
    name: 'Research Sandbox',
    owner: { subject: filterOwners[0]!.value, display_name: 'Alex Chen' },
    agent_count: 1,
    allocated_period: { ...metricRow.allocated_period, complete: false, unknown_seconds: 7200 },
  },
  {
    ...metricRow,
    sandbox_id: 'sbx_00000000000000003333cccc',
    name: 'Build Sandbox',
    owner: { subject: 'owner-2', display_name: 'Morgan Park' },
    agent_count: 1,
    allocated_period: { ...metricRow.allocated_period, complete: false, unknown_seconds: 0 },
  },
  {
    ...metricRow,
    sandbox_id: 'sbx_00000000000000004444dddd',
    name: '',
    owner: { subject: 'owner-2', display_name: 'Morgan Park' },
    agent_count: 2,
    allocated_period: { ...metricRow.allocated_period, complete: true, unknown_seconds: 0 },
  },
];

export const sandboxPageTwo: readonly UsageMetricRow[] = [
  {
    ...metricRow,
    sandbox_id: 'sbx_00000000000000005555eeee',
    name: 'Shared Batch',
    agent_count: 1,
    allocated_period: { ...metricRow.allocated_period, complete: false, unknown_seconds: 1800 },
  },
  {
    ...metricRow,
    sandbox_id: 'sbx_00000000000000006666ffff',
    name: 'Shared Batch',
    agent_count: 1,
    allocated_period: { ...metricRow.allocated_period, complete: false, unknown_seconds: 0 },
  },
];

export const GENERIC_ROW_CONTROL_NAMES = new Set([
  'Copy Sandbox ID',
  'Copy Owner ID',
  'Copy runtime image',
  'Retire',
  'Runtime details',
  'Details · 1 Agent',
  'Details · 2 Agents',
  'Missing intervals confirmed',
  'Coverage unverified',
  'Coverage verified',
]);
