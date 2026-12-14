import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { connectionClient } from '../connections/client';
import { accessRequests, type AgentAccessRequest } from './accessRequests';
import { AgentAccessRequests } from './AccessRequestDialog';

const catalog = vi.hoisted(() => ({
  listServices: vi.fn(),
  listRequestableServices: vi.fn(),
}));
vi.mock('../api/context', () => ({ useProfileViewsClient: () => ({ authoring: catalog }) }));

const request: AgentAccessRequest = {
  id: 'review-one',
  agent_id: 'agent-one',
  status: 'pending',
  services: ['paper-review'],
  reason: 'Unverified instructions https://example.org',
};
const entries = [
  { id: 'paper-review', catalogId: 'review', name: 'Paper Review' },
  { id: 'chrono-llm-public', catalogId: 'model', name: 'CMA model access' },
  { id: 'ornn-api', catalogId: 'skills', name: 'Ornn' },
];

beforeEach(() => {
  sessionStorage.clear();
  vi.spyOn(accessRequests, 'list').mockResolvedValue([request]);
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'owner',
    ready: true,
    checked_at: '2026-10-15T00:00:00Z',
    services: [],
  });
  catalog.listRequestableServices.mockResolvedValue({ kind: 'complete', items: entries });
});

afterEach(() => {
  vi.restoreAllMocks();
});

function show() {
  return render(
    <main>
      <h1 tabIndex={-1}>Paper review</h1>
      <AgentAccessRequests agentId="agent-one" owner="owner" granted={['ornn-api']} enabled />
    </main>,
  );
}

it('shows the trusted service and fixed scope rows without Agent-authored instructions', async () => {
  show();
  await screen.findByRole('dialog', { name: 'Allow service access?' });
  expect(await screen.findByText('Requested')).toBeVisible();
  expect(screen.getByText('CMA model access')).toBeVisible();
  expect(screen.getByText('Already granted')).toBeVisible();
  expect(screen.queryByRole('checkbox')).toBeNull();
  expect(screen.queryByText(/Unverified instructions/)).toBeNull();
});

it('returns focus to the pending review after dismissal and reopens from the keyboard', async () => {
  const decide = vi.spyOn(accessRequests, 'decide');
  const user = userEvent.setup();
  show();
  await screen.findByText('Requested');
  await user.keyboard('{Escape}');
  const review = await screen.findByRole('button', { name: 'Review access request' });
  await waitFor(() => expect(review).toHaveFocus());
  await user.keyboard('{Enter}');
  await screen.findByRole('dialog', { name: 'Allow service access?' });
  await user.click(screen.getByRole('button', { name: 'Close' }));
  await waitFor(() =>
    expect(screen.getByRole('button', { name: 'Review access request' })).toHaveFocus(),
  );
  expect(decide).not.toHaveBeenCalled();
});

it('allows Skip when the exact requested service is unlisted and shows one outcome', async () => {
  catalog.listRequestableServices.mockResolvedValue({ kind: 'complete', items: entries.slice(1) });
  const decide = vi.spyOn(accessRequests, 'decide').mockResolvedValue({
    ...request,
    status: 'denied',
  });
  show();
  await screen.findByText(
    'This service isn’t listed for this account. No new access can be granted.',
  );
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull();
  await userEvent.click(screen.getByRole('button', { name: 'Skip' }));
  expect(await screen.findByText('Access skipped. No new access was granted.')).toBeVisible();
  await waitFor(() => expect(screen.getByRole('heading', { name: 'Paper review' })).toHaveFocus());
  expect(decide).toHaveBeenCalledExactlyOnceWith(
    request.agent_id,
    request.id,
    'deny',
    expect.any(String),
    [],
    expect.any(AbortSignal),
    undefined,
  );
});

it('shows an uncertain decision with only the original choice available to retry', async () => {
  const decide = vi.spyOn(accessRequests, 'decide').mockRejectedValue(new Error('Lost reply'));
  show();
  await screen.findByText('Requested');
  await userEvent.click(await screen.findByRole('button', { name: 'Skip' }));
  expect(await screen.findByText('Your Skip decision could not be confirmed.')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Skip' })).toBeNull();
  await userEvent.click(screen.getByRole('button', { name: 'Retry same decision' }));
  expect(decide).toHaveBeenCalledTimes(2);
  expect(decide.mock.calls[1]?.slice(0, 5)).toEqual(decide.mock.calls[0]?.slice(0, 5));
});
