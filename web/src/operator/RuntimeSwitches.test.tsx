import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { renderWithQueryClient as render } from '../test/query';
import { ApiError } from '@cma/client';
import { operatorClient } from './testFixtures';
import { RuntimeSwitches } from './RuntimeSwitches';

const registry = [
  {
    key: 'EXAMPLE_TRACE',
    service: 'agent_manager',
    description: 'Trace operations.',
    default: true,
    failure_policy: 'hold_last_valid',
  },
  {
    key: 'EXAMPLE_TIMING',
    service: 'agent_manager',
    description: 'Measure reads.',
    default: false,
    failure_policy: 'hold_last_valid',
  },
  {
    key: 'EXAMPLE_GATEWAY',
    service: 'event_gateway',
    description: 'Gateway diagnostics.',
    default: false,
    failure_policy: 'hold_last_valid',
  },
];

it('shows reported effective values and their source without exposing a writer', async () => {
  const client = operatorClient();
  client.admin.readRuntimeSwitches.mockResolvedValue({
    source: 'platform',
    freshness: 'stale',
    editable: true,
    version: null,
    source_age_ms: 3000,
    registry,
    values: { EXAMPLE_TRACE: false, EXAMPLE_GATEWAY: true },
    overrides: null,
  });
  render(<RuntimeSwitches client={client} />);
  const table = within(await screen.findByRole('table', { name: 'Runtime switch values' }));
  expect(screen.getByText(/Source.*Platform.*Freshness.*Stale/)).toBeVisible();
  expect(table.getByRole('row', { name: /EXAMPLE_TRACE/ })).toHaveTextContent('Disabled');
  expect(table.getByRole('row', { name: /EXAMPLE_TIMING/ })).toHaveTextContent('Unknown');
  expect(table.queryByRole('row', { name: /EXAMPLE_GATEWAY/ })).toBeNull();
  expect(screen.queryByRole('checkbox')).toBeNull();
  expect(screen.queryByRole('button')).toBeNull();
});

it.each([
  [404, 'Runtime switches are unavailable on this server.'],
  [403, 'Permission to read runtime switches was denied.'],
  [503, 'Could not read runtime switches.'],
] as const)('keeps a %s read distinct from a disabled switch', async (status, message) => {
  const client = operatorClient();
  client.admin.readRuntimeSwitches.mockRejectedValue(new ApiError(status, 'Unavailable'));
  render(<RuntimeSwitches client={client} />);
  expect(await screen.findByText(message)).toBeVisible();
  expect(screen.queryByRole('table')).toBeNull();
});

it('refreshes a failed read and shows the switches the next read reports', async () => {
  const client = operatorClient();
  const user = userEvent.setup();
  client.admin.readRuntimeSwitches
    .mockRejectedValueOnce(new ApiError(503, 'Unavailable'))
    .mockResolvedValueOnce({
      source: 'environment',
      freshness: 'environment',
      editable: false,
      version: null,
      source_age_ms: null,
      registry,
      values: { EXAMPLE_TRACE: true },
      overrides: null,
    });
  render(<RuntimeSwitches client={client} />);
  expect(await screen.findByText('Could not read runtime switches.')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Refresh switches' }));
  const table = within(await screen.findByRole('table', { name: 'Runtime switch values' }));
  expect(table.getByRole('row', { name: /EXAMPLE_TRACE/ })).toHaveTextContent('Enabled');
  expect(client.admin.readRuntimeSwitches).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole('button', { name: 'Refresh switches' })).toBeNull();
  expect(screen.getByRole('heading', { name: 'Agent Manager runtime switches' })).toHaveFocus();
});
