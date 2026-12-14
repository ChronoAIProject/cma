import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import type { SkillCatalogClient } from '../../profiles/client';
import { QueryAuthorityEpoch } from '../queryIdentity';
import { resolveListing, useKnownChoices, usePickerSkills } from './pickers';

it('never exposes cached picker labels at a different authority epoch', () => {
  let epoch = 0;
  const client = {};
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>
  );
  const hook = renderHook(({ items }) => useKnownChoices(items, client), {
    initialProps: { items: [{ id: 'previous' }] },
    wrapper,
  });
  hook.rerender({ items: [] });
  expect(hook.result.current?.has('previous')).toBe(true);
  epoch = 1;
  hook.rerender({ items: [] });
  expect(hook.result.current?.has('previous')).toBeUndefined();
  hook.rerender({ items: [{ id: 'current' }] });
  expect([...hook.result.current!.keys()]).toEqual(['current']);
});

it('cancels an old skill search while debouncing the replacement search', async () => {
  let finish!: (page: { items: [] }) => void;
  const searchSkills = vi
    .fn<SkillCatalogClient['searchSkills']>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce({ items: [] });
  const catalog = { searchSkills };
  const hook = renderHook(({ query }) => usePickerSkills(catalog, query), {
    initialProps: { query: 'old' },
  });
  expect(hook.result.current.loading).toBe(true);
  await waitFor(() => expect(searchSkills).toHaveBeenCalledOnce());
  hook.rerender({ query: 'new' });
  expect(searchSkills.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  await act(async () => finish({ items: [] }));
  await waitFor(() => expect(hook.result.current.loading).toBe(false));
  expect(hook.result.current.items).toEqual([]);
  expect(searchSkills.mock.calls.map(([query]) => query)).toEqual(['old', 'new']);
});

it('resolves eligible unconnected services and retained grants by their catalog labels', () => {
  const service = {
    id: 'paper-review',
    catalogId: 'catalog-review',
    name: 'Paper Review',
    auth_method: 'none',
    connected: false,
  };
  const catalog = { kind: 'complete', items: [service] } as const;
  expect(resolveListing(service.id, catalog, new Set())).toEqual({
    kind: 'requestable',
    label: 'Paper Review',
  });
  expect(resolveListing(service.id, catalog, new Set([service.id]))).toEqual({
    kind: 'granted',
    label: 'Paper Review',
  });
});

it('distinguishes an exact complete miss from unverified membership and preserves grants', () => {
  const id = 'paper-review';
  const noGrants = new Set<string>();
  expect(resolveListing(id, { kind: 'complete', items: [] }, noGrants)).toEqual({
    kind: 'unlisted',
  });
  expect(resolveListing(id, { kind: 'checking' }, noGrants)).toEqual({ kind: 'checking' });
  expect(resolveListing(id, { kind: 'unavailable' }, noGrants)).toEqual({
    kind: 'unavailable',
  });
  expect(resolveListing(id, { kind: 'unsupported' }, noGrants)).toEqual({
    kind: 'unavailable',
  });
  expect(resolveListing(id, { kind: 'complete', items: [] }, new Set([id]))).toEqual({
    kind: 'granted',
    label: 'Service unavailable',
  });
});
