import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { teamChannel } from '../../../build/fixtures/eventGateway';
import { ChannelEditor } from '../ChannelEditor';
import { fixtureProfile } from './model.fixtures';

afterEach(() => vi.unstubAllGlobals());

it('keeps the original producer request after loss and distinguishes a subsequent conflict', async () => {
  const fetcher = vi
    .fn<typeof fetch>()
    .mockRejectedValueOnce(new Error('Response lost'))
    .mockImplementationOnce(async () =>
      Response.json(
        { code: 'conflict', detail: 'The channel version has changed' },
        { status: 409 },
      ),
    );
  vi.stubGlobal('fetch', fetcher);
  const done = vi.fn();
  render(
    <ChannelEditor
      channel={teamChannel}
      section={{ kind: 'producer', index: 0 }}
      onDone={done}
      denied={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: 'Save producer' }));
  expect(await screen.findByText(/Save result unconfirmed/)).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Retry same request' }));
  expect(await screen.findByText(/Channel version conflict/)).toBeVisible();
  const [first, retry] = fetcher.mock.calls.map(([, request]) => request);
  expect(first?.body).toBeTruthy();
  expect(retry?.body).toBe(first?.body);
  const key = new Headers(first?.headers).get('Idempotency-Key');
  expect(key).toBeTruthy();
  expect(new Headers(retry?.headers).get('Idempotency-Key')).toBe(key);
  expect(done).not.toHaveBeenCalled();
});

it.each([200, 409])('retries the original full update and handles status %s', async (status) => {
  const channel = {
    ...teamChannel,
    definition: {
      ...teamChannel.definition,
      profile: fixtureProfile('local-owner'),
    },
  };
  const saved = {
    ...channel,
    version: channel.version + 1,
    definition: { ...channel.definition, name: 'Updated channel' },
  };
  const fetcher = vi
    .fn<typeof fetch>()
    .mockRejectedValueOnce(new Error('Response lost'))
    .mockResolvedValueOnce(
      new Response(
        JSON.stringify(
          status === 200 ? saved : { code: 'conflict', detail: 'The channel version has changed' },
        ),
        { status, headers: { 'content-type': 'application/json' } },
      ),
    );
  vi.stubGlobal('fetch', fetcher);
  const done = vi.fn();
  render(<ChannelEditor channel={channel} onDone={done} denied={vi.fn()} />);
  fireEvent.change(screen.getByLabelText('Channel name'), { target: { value: 'Updated channel' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save channel' }));
  fireEvent.click(await screen.findByRole('button', { name: 'Retry same request' }));
  await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2));
  const [first, second] = fetcher.mock.calls.map(([, request]) => request);
  const key = new Headers(first?.headers).get('Idempotency-Key');
  expect(key).toBeTruthy();
  expect(new Headers(second?.headers).get('Idempotency-Key')).toBe(key);
  expect(second?.body).toBe(first?.body);
  if (status === 200) {
    await waitFor(() => expect(done).toHaveBeenCalledWith(saved));
    expect(screen.queryByRole('button', { name: 'Retry same request' })).toBeNull();
  } else {
    expect(await screen.findByText('The channel version has changed')).toBeVisible();
    expect(screen.getByLabelText('Channel name')).toHaveValue('Updated channel');
    expect(screen.getByRole('button', { name: 'Retry same request' })).toBeVisible();
    expect(done).not.toHaveBeenCalled();
  }
});
