import { ApiError } from '@cma/client';
import { act, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { AgentProfileContent, ProfileEditorClient } from '../../profiles/client';
import { AGENT_PROFILE, profileClient } from '../../test/profiles';
import { renderHookWithQueryClient } from '../../test/query';
import { QueryIdentityProvider } from '../QueryIdentityProvider';
import { useProfileEditor } from './editor';

const initial = { name: '', description: '', content: AGENT_PROFILE.draft };
const validate = () => ({});
type ReadProfile = ProfileEditorClient<AgentProfileContent>['readProfile'];

it('opens a blank draft without issuing an existing profile read', () => {
  const readProfile = vi.fn<ReadProfile>();
  const client = profileClient({ readProfile });
  const hook = renderHookWithQueryClient(() =>
    useProfileEditor(client, undefined, initial, validate),
  );
  expect(hook.result.current).toMatchObject({ profile: undefined, draft: initial, loading: false });
  expect(readProfile).not.toHaveBeenCalled();
});

it('refreshes a saved draft and clears a refused profile before explicit retry', async () => {
  const replacement = { ...AGENT_PROFILE, name: 'Current fixture draft' };
  let finish!: (value: typeof AGENT_PROFILE) => void;
  const readProfile = vi
    .fn<ReadProfile>()
    .mockResolvedValueOnce(AGENT_PROFILE)
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockRejectedValueOnce(new ApiError(403, 'Fixture forbidden'))
    .mockRejectedValueOnce(new ApiError(503, 'Fixture outage'))
    .mockResolvedValueOnce(replacement);
  const client = profileClient({ readProfile });
  const hook = renderHookWithQueryClient(() =>
    useProfileEditor(client, AGENT_PROFILE.id, initial, validate),
  );
  expect(hook.result.current.loading).toBe(true);
  await waitFor(() => expect(hook.result.current.profile).toEqual(AGENT_PROFILE));
  act(() => hook.result.current.reload());
  expect(hook.result.current.draft.name).toBe(AGENT_PROFILE.name);
  await act(async () => finish(replacement));
  await waitFor(() => expect(hook.result.current.profile).toEqual(replacement));
  act(() => hook.result.current.reload());
  await waitFor(() => expect(hook.result.current.readError).toBeDefined());
  expect(hook.result.current.profile).toBeUndefined();
  expect(readProfile).toHaveBeenCalledTimes(3);
  await act(async () => hook.result.current.reload());
  await waitFor(() => expect(readProfile).toHaveBeenCalledTimes(4));
  await waitFor(() => expect(hook.result.current.readError).toBeDefined());
  act(() => hook.result.current.reload());
  await waitFor(() => expect(hook.result.current.profile).toEqual(replacement));
});

it('clears an earlier account draft and ignores an unsettled read after unmount', async () => {
  let finish!: (value: typeof AGENT_PROFILE) => void;
  const readProfile = vi
    .fn<ReadProfile>()
    .mockResolvedValueOnce(AGENT_PROFILE)
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
  const client = profileClient({ readProfile });
  function Draft() {
    const { draft } = useProfileEditor(client, AGENT_PROFILE.id, initial, validate);
    return <output>{draft.name || 'Empty draft'}</output>;
  }
  const draw = (epoch: number) => (
    <QueryIdentityProvider epoch={epoch}>
      <Draft key={epoch} />
    </QueryIdentityProvider>
  );
  const view = render(draw(1));
  await screen.findByText(AGENT_PROFILE.name);
  view.rerender(draw(2));
  expect(screen.queryByText(AGENT_PROFILE.name)).not.toBeInTheDocument();
  await screen.findByText('Empty draft');
  await waitFor(() => expect(readProfile).toHaveBeenCalledTimes(2));
  const signal = readProfile.mock.calls[1]?.[1]?.signal;
  view.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => finish(AGENT_PROFILE));
  expect(screen.queryByText(AGENT_PROFILE.name)).not.toBeInTheDocument();
});
