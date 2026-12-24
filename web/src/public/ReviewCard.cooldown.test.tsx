import '../test/connectedAccounts';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { PUBLIC_RECORD, PUBLIC_TRUST, publicClient } from '../test/public';
import { retrySentence } from '../vocabulary/limits';
import { ReviewCard } from './ReviewCard';

const reveal = vi.fn();
beforeEach(() => {
  vi.useFakeTimers();
  reveal.mockClear();
  Element.prototype.scrollIntoView = reveal;
  vi.stubGlobal('fetch', async () =>
    Response.json({
      authenticated: true,
      subject: 'owner',
      visitor: true,
      capabilities: ['launch_triggers'],
    }),
  );
});
afterEach(() => {
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sessionStorage.clear();
});
const tick = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
const button = () => screen.getByRole('button', { name: /^(Continue|Try again)$/ });
const press = async () => {
  fireEvent.click(button());
  await tick();
};

async function submit(client: ReturnType<typeof publicClient>) {
  render(
    <ReviewCard
      expectedSubject="owner"
      client={client}
      record={PUBLIC_TRUST}
      onChanged={vi.fn()}
      onClose={vi.fn()}
    />,
  );
  await tick();
  fireEvent.click(screen.getByRole('checkbox'));
  await press();
}

async function refuse(retryAfterMs?: number) {
  const client = publicClient();
  const start = vi
    .mocked(client.requests.start)
    .mockRejectedValueOnce(new ApiError(429, 'Refused', 'rate_limited', undefined, retryAfterMs))
    .mockResolvedValue(PUBLIC_RECORD);
  await submit(client);
  expect(start).toHaveBeenCalledOnce();
  return start;
}

it('waits until the stated time, then sends the original request', async () => {
  const start = await refuse(35_000);
  expect(screen.getByRole('alert').textContent).toBe(
    `Too many requests in a short time. ${retrySentence(Date.now() + 35_000)}`,
  );
  expect(button()).toBeDisabled();
  expect(reveal.mock.contexts).toContain(screen.getByRole('alert'));
  await tick(34_999);
  await press();
  expect(button()).toBeDisabled();
  expect(start).toHaveBeenCalledOnce();
  await tick(1);
  expect(button()).toBeEnabled();
  await press();
  expect(start).toHaveBeenCalledTimes(2);
  expect(start.mock.calls[1]).toEqual(start.mock.calls[0]);
});

it('can be sent again at once when the server states no time', async () => {
  const start = await refuse();
  expect(screen.getByRole('alert').textContent).toBe(
    'Too many requests in a short time. Wait a moment, then try again.',
  );
  expect(button()).toBeEnabled();
  await press();
  expect(start).toHaveBeenCalledTimes(2);
});

it('does not hold back a storage check behind an earlier stated time', async () => {
  const setItem = vi.spyOn(Storage.prototype, 'setItem');
  const client = publicClient();
  vi.mocked(client.requests.start).mockImplementationOnce(async () => {
    // The refusal arrives, but its recovery record can no longer be saved.
    setItem.mockImplementation(() => {
      throw new Error('Storage unavailable');
    });
    throw new ApiError(429, 'Refused', 'rate_limited', undefined, 35_000);
  });
  await submit(client);
  expect(screen.getByRole('alert')).toHaveTextContent(/could not save/);
  expect(button()).toBeEnabled();
});
