import { act, renderHook, waitFor } from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { expect, it, vi } from 'vitest';
import { createProfileViewsClient } from '../../api/profiles';
import { transport } from '../../api-client/tests/resource-fixtures';
import type { SkillCatalogClient } from '../../profiles/client';
import { QueryAuthorityEpoch } from '../queryIdentity';
import { deferred } from '../testing/deferred.test-support';
import { resolveListing, useKnownChoices, usePickerServices, usePickerSkills } from './pickers';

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

it('loads unconnected requestable services through the scoped read and keeps legacy reads separate', async () => {
  const t = transport();
  const entry = { id: 'paper-review', catalog_id: 'catalog-review', name: 'Paper Review' };
  const expected = [{ id: entry.id, catalogId: entry.catalog_id, name: entry.name }];
  t.answer({
    view: 'requestable',
    complete: true,
    items: [{ ...entry, auth_method: 'none', connected: false }],
  });
  const { authoring } = createProfileViewsClient(t.client);
  const scoped = renderHook(() => usePickerServices(authoring, 'requestable', 'agt-example'));
  await waitFor(() =>
    expect(scoped.result.current.catalog).toEqual({
      kind: 'complete',
      items: expected,
    }),
  );
  expect(scoped.result.current.data).toEqual(expected);
  t.answer([entry]);
  const legacy = renderHook(() => usePickerServices(authoring));
  await waitFor(() => expect(legacy.result.current.data).toEqual(expected));
  expect(t.calls.map(({ url }) => new URL(url).search)).toEqual(['?view=requestable', '']);
});

it('uses the legacy flow only after unsupported negotiation and leaves failed reads unavailable', async () => {
  const t = transport();
  t.fetch.mockResolvedValueOnce(Response.json([]));
  t.answer([{ id: 'existing', name: 'Existing Service' }]);
  const { authoring } = createProfileViewsClient(t.client);
  const hook = renderHook(({ agent }) => usePickerServices(authoring, 'requestable', agent), {
    initialProps: { agent: 'agt-first' },
  });
  await waitFor(() => expect(hook.result.current.catalog.kind).toBe('unsupported'));
  expect(hook.result.current.data).toMatchObject([{ id: 'existing' }]);
  t.answer({ status: 503, code: 'catalog_unavailable', detail: 'Catalog unavailable' }, 503);
  hook.rerender({ agent: 'agt-second' });
  expect(hook.result.current.catalog.kind).toBe('checking');
  await waitFor(() => expect(hook.result.current.catalog.kind).toBe('unavailable'));
  expect(hook.result.current.data).toBeUndefined();
  expect(t.fetch.mock.calls.map(([url]) => new URL(String(url)).search)).toEqual([
    '?view=requestable',
    '',
    '?view=requestable',
  ]);
});

it('ignores a requestable catalog that settles after the authority epoch changes', async () => {
  const t = transport();
  const previous = deferred<Response>();
  t.fetch.mockReturnValueOnce(previous.promise);
  t.answer({ view: 'requestable', complete: true, items: [] });
  const { authoring } = createProfileViewsClient(t.client);
  let epoch = 0;
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>
  );
  const { result, rerender } = renderHook(
    () => usePickerServices(authoring, 'requestable', 'agt-example'),
    { wrapper },
  );
  await waitFor(() => expect(t.fetch).toHaveBeenCalledOnce());

  epoch = 1;
  rerender();
  await waitFor(() => expect(result.current.catalog).toEqual({ kind: 'complete', items: [] }));
  expect(t.fetch.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);

  await act(async () => {
    previous.resolve(
      Response.json({
        view: 'requestable',
        complete: true,
        items: [{ id: 'paper-review', catalog_id: 'catalog-review', name: 'Paper Review' }],
      }),
    );
  });
  expect(resolveListing('paper-review', result.current.catalog, new Set())).toEqual({
    kind: 'unlisted',
  });
  expect(t.fetch).toHaveBeenCalledTimes(2);
});
