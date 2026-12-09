import { act } from '@testing-library/react';
import { AgentSurface, SharedAgent } from '../ConsolePages';

export async function prepareAgentRoute(): Promise<void> {
  // Let fixture assertions measure the rendered route after the cold module load.
  await Promise.all([AgentSurface.load(), SharedAgent.load()]);
}

export async function renderAgentRoute<T>(renderFixture: () => T): Promise<T> {
  await prepareAgentRoute();
  return act(async () => renderFixture());
}
