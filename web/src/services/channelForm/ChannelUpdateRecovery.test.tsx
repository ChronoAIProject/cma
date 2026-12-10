import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { teamChannel } from '../../../build/fixtures/eventGateway';
import { ChannelStudio } from '../studio/ChannelStudio';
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
    <ChannelStudio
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

it.each(['confirmed', 'conflict', 'missing address'] as const)(
  'recovers an update with %s',
  async (result) => {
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
    let committed = channel;
    let effects = 0;
    const fetcher = vi
      .fn<typeof fetch>()
      .mockImplementationOnce(async () => {
        if (result !== 'conflict') {
          committed = saved;
          effects++;
        }
        throw new Error('Response lost');
      })
      .mockImplementationOnce(
        async () =>
          new Response(
            JSON.stringify(
              result === 'conflict'
                ? { code: 'conflict', detail: 'The channel version has changed' }
                : result === 'missing address'
                  ? { ...committed, channel_id: null }
                  : committed,
            ),
            {
              status: result === 'conflict' ? 409 : 200,
              headers: { 'content-type': 'application/json' },
            },
          ),
      );
    vi.stubGlobal('fetch', fetcher);
    const done = vi.fn();
    render(<ChannelStudio channel={channel} onDone={done} denied={vi.fn()} />);
    fireEvent.change(screen.getByLabelText('Channel name'), {
      target: { value: 'Updated channel' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Save configuration' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Retry same request' }));
    await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2));
    const [first, second] = fetcher.mock.calls.map(([, request]) => request);
    const key = new Headers(first?.headers).get('Idempotency-Key');
    expect(key).toBeTruthy();
    expect(new Headers(second?.headers).get('Idempotency-Key')).toBe(key);
    expect(second?.body).toBe(first?.body);
    if (result === 'confirmed') {
      await waitFor(() => expect(done).toHaveBeenCalledWith(saved));
      expect(done).toHaveBeenCalledTimes(1);
      expect(effects).toBe(1);
      expect(screen.queryByRole('button', { name: 'Retry same request' })).toBeNull();
    } else {
      expect(
        await screen.findByText(
          result === 'conflict'
            ? 'The channel version has changed'
            : /The saved channel identity or version could not be confirmed/,
        ),
      ).toBeVisible();
      expect(screen.getByLabelText('Channel name')).toHaveValue('Updated channel');
      expect(screen.getByRole('button', { name: 'Retry same request' })).toBeVisible();
      expect(done).not.toHaveBeenCalled();
    }
  },
);

it('admits only one save when both submission surfaces are activated together', async () => {
  const fetcher = vi.fn<typeof fetch>().mockRejectedValue(new Error('Response lost'));
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelStudio channel={teamChannel} onDone={vi.fn()} denied={vi.fn()} />);
  const channelForm = screen.getByRole('button', { name: 'Save configuration' }).closest('form')!;
  const routingForm = screen.getByRole('button', { name: 'Save routing' }).closest('form')!;
  // Native submission can race a second form before the disabled UI renders.
  fireEvent.submit(channelForm);
  fireEvent.submit(routingForm);
  await screen.findByRole('button', { name: 'Retry same request' });
  expect(fetcher).toHaveBeenCalledTimes(1);
});
