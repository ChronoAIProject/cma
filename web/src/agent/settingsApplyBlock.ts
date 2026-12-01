import type { AgentStatus } from '../api/types';

export type SettingsApplyBlock = 'startup' | 'turn' | 'unavailable';

export function settingsApplyBlock(
  status: AgentStatus,
  activeTurn: boolean,
  otherWorkPending: boolean,
): SettingsApplyBlock | undefined {
  if (status === 'starting') return 'startup';
  if (activeTurn || status === 'working' || status === 'waiting_approval') return 'turn';
  if (status !== 'ready' || otherWorkPending) return 'unavailable';
  return undefined;
}
