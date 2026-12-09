import type { AgentDetail } from '../api/types';

/** Match the public desktop service's runtime availability gate. */
export function desktopRuntimeReady(detail: Pick<AgentDetail, 'status' | 'sandbox'>) {
  return (
    detail.sandbox.status === 'active' &&
    ['starting', 'ready', 'working', 'waiting_approval'].includes(detail.status)
  );
}
