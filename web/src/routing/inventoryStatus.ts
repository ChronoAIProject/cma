import type { AgentStatus } from '@cma/client';

export const inventoryStatuses = [
  'starting',
  'ready',
  'working',
  'waiting_approval',
  'paused',
  'stopping',
  'stopped',
  'restarting',
  'deleting',
  'failed',
  'deleted',
] as const satisfies readonly AgentStatus[];

export type InventoryStatus = 'all' | (typeof inventoryStatuses)[number];

export function readInventoryStatus(value: unknown): InventoryStatus | undefined {
  return inventoryStatuses.find((status) => status === value);
}
