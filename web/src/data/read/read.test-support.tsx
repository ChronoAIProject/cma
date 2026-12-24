import { ApiError } from '@cma/client';
import { focusManager, onlineManager, QueryClientProvider } from '@tanstack/react-query';
import { act, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, vi } from 'vitest';
import { unavailableClient, type CmaWebClient } from '../../api/client';
import { CmaReadScope } from '../../api/context';
import { createQueryClient } from '../queryClient';
import { QueryIdentity, useQueryIdentity } from '../queryIdentity';
import { defineRead } from './spec';

export interface Bot {
  readonly id: string;
  readonly busy: boolean;
}
export const idle: Bot = { id: 'b1', busy: false };
export const busy: Bot = { id: 'b1', busy: true };

export const get = vi.fn<(id: string, signal: AbortSignal) => Promise<Bot>>();
export const owner = vi.fn<(id: string) => Promise<string>>();
export const list = vi.fn<(page: number, signal: AbortSignal) => Promise<readonly string[]>>();

export const detail = defineRead({
  name: 'test.detail',
  freshFor: 30_000,
  read: (_client, id: string, signal) => get(id, signal),
  about: (id) => ({ bot: id }),
  every: (value) => (value?.busy ? 2_000 : 60_000),
});
/** What a spec still has to say is its name and which resource the value belongs to. */
export const readsOwner = {
  freshFor: 30_000,
  read: (_client: CmaWebClient, id: string) => owner(id),
};
/** A second endpoint about the same resource. */
export const ownerOf = defineRead({
  ...readsOwner,
  name: 'test.owner',
  about: (id) => ({ bot: id }),
});
export const all = defineRead({
  name: 'test.list',
  partOf: 'Every account has its own list.',
  freshFor: 30_000,
  read: (_client, page: number, signal) => list(page, signal),
  without: (ids, isRefused) => ids.filter((id) => !isRefused({ bot: id })),
});
export const polledList = defineRead({ ...all, name: 'test.polledList', every: () => 5_000 });

const signedIn = () => ({
  cache: createQueryClient(),
  epoch: 0,
  /** A test that interrupts the sign-in sets a signal that it can abort. */
  session: undefined as AbortSignal | undefined,
  verified: true,
  client: unavailableClient,
});
/** What the app around the tested hook has. Change it and render again. */
export const app = signedIn();

export function App({ children }: { readonly children: ReactNode }) {
  const { cache, epoch, session, verified, client } = app;
  const authority = useQueryIdentity(cache, epoch, session, verified);
  return (
    <QueryClientProvider client={cache}>
      <QueryIdentity value={authority}>
        <CmaReadScope client={client}>{children}</CmaReadScope>
      </QueryIdentity>
    </QueryClientProvider>
  );
}

export const open = <T,>(hook: () => T) => renderHook(hook, { wrapper: App });

/** One extra millisecond delivers what the last timer told React Query to announce. */
export const tick = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms + 1));

/** The first act commits the emptied cache. Only then can the new account start to read. */
export async function switchAccount(rerender: () => void) {
  app.epoch += 1;
  rerender();
  await tick();
  await tick();
}

export const failure = (status: number, wait?: number) =>
  new ApiError(status, `answer ${String(status)}`, undefined, undefined, wait);

export function setUpReads() {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(Math, 'random').mockReturnValue(0);
    Object.assign(app, signedIn());
    get.mockReset().mockImplementation(async (id) => ({ id, busy: false }));
    owner.mockReset().mockResolvedValue('me');
    list.mockReset().mockResolvedValue(['b1', 'b2']);
  });
  afterEach(() => {
    focusManager.setFocused(undefined);
    onlineManager.setOnline(true);
    vi.restoreAllMocks();
    vi.useRealTimers();
  });
}
