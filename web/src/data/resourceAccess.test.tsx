import { ApiError, createClient, type OrganizationChoice } from '@cma/client';
import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useEffectiveResourceAccess, useResourceOrganizations } from './resourceAccess';

function fixture() {
  const client = createClient({ fetch: vi.fn() });
  const organizations = vi.spyOn(client.resourceAccess, 'organizations');
  const effective = vi.spyOn(client.resourceAccess, 'effective');
  return { client, organizations, effective };
}

it('loads an empty organization list after a transient failure and blocks reads while disabled', async () => {
  const { client, organizations } = fixture();
  organizations
    .mockRejectedValueOnce(new ApiError(503, 'Temporarily unavailable'))
    .mockResolvedValueOnce({ items: [] });
  const hook = renderHook(({ enabled }) => useResourceOrganizations(client, enabled), {
    initialProps: { enabled: false },
  });
  expect(hook.result.current.state.status).toBe('loading');
  expect(organizations).not.toHaveBeenCalled();
  hook.rerender({ enabled: true });
  await waitFor(() =>
    expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 503 }),
  );
  act(() => hook.result.current.reload());
  await waitFor(() => expect(hook.result.current.state).toEqual({ status: 'ready', value: [] }));
  expect(organizations).toHaveBeenCalledTimes(2);
});

it('clears access when the resource changes and surfaces permanent denial', async () => {
  const { client, effective } = fixture();
  effective
    .mockResolvedValueOnce({
      capabilities: ['view_details'],
      revalidate_at: null,
      policy_revision: 1,
    })
    .mockRejectedValueOnce(new ApiError(403, 'Access denied'));
  const hook = renderHook(({ id }) => useEffectiveResourceAccess(client, 'agent', id), {
    initialProps: { id: 'agt_first' },
  });
  await waitFor(() => expect(hook.result.current.state.status).toBe('ready'));
  hook.rerender({ id: 'agt_second' });
  expect(hook.result.current.state).toEqual({ status: 'loading' });
  await waitFor(() =>
    expect(hook.result.current.state).toMatchObject({ status: 'error', httpStatus: 403 }),
  );
  expect(effective.mock.calls.map(([kind, id]) => [kind, id])).toEqual([
    ['agent', 'agt_first'],
    ['agent', 'agt_second'],
  ]);
});

it('aborts organization discovery on unmount and reads afresh after a late page', async () => {
  const { client, organizations } = fixture();
  let finish!: (page: { items: OrganizationChoice[] }) => void;
  organizations.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  organizations.mockResolvedValueOnce({ items: [] });
  const mount = () => renderHook(() => useResourceOrganizations(client));
  const former = mount();
  await waitFor(() => expect(organizations).toHaveBeenCalledOnce());
  former.unmount();
  expect(organizations.mock.calls[0]?.[0]?.signal?.aborted).toBe(true);
  await act(async () =>
    finish({ items: [{ id: 'fixture-team', role: 'admin', display_name: 'Former team' }] }),
  );
  const current = mount();
  await waitFor(() => expect(current.result.current.state).toEqual({ status: 'ready', value: [] }));
  expect(organizations).toHaveBeenCalledTimes(2);
});
