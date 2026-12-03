import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import type { SkillCatalogClient } from '../../profiles/client';
import { QueryAuthorityEpoch } from '../queryIdentity';
import { useKnownChoices, usePickerSkills } from './pickers';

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
