import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { QueryIdentityProvider } from '../QueryIdentityProvider';
import { usePartitionRead } from './partitions';

const scope = { subject: 'first', record: 'record', channel: 'channel', version: 3 };
const mapping = {
  consumer_id: 'default',
  transport_conversation_id: 'conversation',
  mapping: {
    binding_id: 'binding',
    generation: 1,
    conversation_id: 'example',
    agent_id: 'agent',
    state: 'ready',
  },
};

function Wrapper({ children }: { children: ReactNode }) {
  return <QueryIdentityProvider epoch={0}>{children}</QueryIdentityProvider>;
}

afterEach(() => vi.unstubAllGlobals());

it('cancels an explicit read when its owner changes and ignores the late response', async () => {
  let respond!: (value: Response) => void;
  const pending = new Promise<Response>((resolve) => {
    respond = resolve;
  });
  const fetch = vi.fn<typeof globalThis.fetch>(() => pending);
  vi.stubGlobal('fetch', fetch);
  const { result, rerender } = renderHook(
    ({ subject }) => usePartitionRead({ ...scope, subject }, 'recovery', true),
    { initialProps: { subject: 'first' }, wrapper: Wrapper },
  );
  const previous = result.current.read;
  expect(fetch).not.toHaveBeenCalled();

  let read!: ReturnType<typeof previous>;
  act(() => {
    read = previous('exact + partition', 'default');
  });
  expect(fetch).toHaveBeenCalledTimes(1);
  const [path, init] = fetch.mock.calls[0]!;
  expect(String(path)).toContain('partition_key=exact+%2B+partition&consumer_id=default');
  expect(init?.signal?.aborted).toBe(false);
  rerender({ subject: 'second' });
  expect(init?.signal?.aborted).toBe(true);

  respond(Response.json(mapping));
  await expect(read).resolves.toBeUndefined();
  await expect(previous('exact + partition', 'default')).resolves.toBeUndefined();
  expect(fetch).toHaveBeenCalledTimes(1);
});
