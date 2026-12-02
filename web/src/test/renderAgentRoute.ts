import { act } from '@testing-library/react';

export async function renderAgentRoute<T>(renderFixture: () => T): Promise<T> {
  // Finish the cold import before rendering so the first content query measures fixture readiness.
  await import('../agent/AgentRoutes');
  return act(async () => renderFixture());
}
