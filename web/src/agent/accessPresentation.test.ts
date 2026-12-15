import { expect, it } from 'vitest';
import { accessServiceRows } from './accessPresentation';

it('keeps mandatory services Required even when both are already in the grants', () => {
  const rows = accessServiceRows(
    {
      id: 'request-one',
      agent_id: 'agent-one',
      status: 'pending',
      reason: 'Fixture proposal',
      services: ['new-service'],
    },
    ['ornn-api', 'optional-service', 'chrono-llm-public'],
    {
      kind: 'complete',
      items: [
        { id: 'new-service', catalogId: 'new', name: 'New service' },
        { id: 'optional-service', catalogId: 'optional', name: 'Optional service' },
      ],
    },
  );

  expect(rows).toEqual([
    { id: 'new-service', label: 'New service', state: 'Requested' },
    { id: 'chrono-llm-public', label: 'CMA model access', state: 'Required' },
    { id: 'ornn-api', label: 'Ornn', state: 'Required' },
    { id: 'optional-service', label: 'Optional service', state: 'Already granted' },
  ]);
});
