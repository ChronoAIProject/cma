import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { ApiError, type EventWorkerProfileRecord } from '@cma/client';
import corpus from '../../../../api/crates/layer1-public/tests/fixtures/public-contract/event-worker-profiles.json';
import {
  creationClient,
  CREATION_AGENT,
  CREATION_SANDBOX,
  CREATION_WORKSPACE,
} from '../../test/creation';
import { renderWithQueryClient } from '../../test/query';
import { EventWorkerEditor } from './Editor';
import { needsNavigationConfirmation, requestNavigation } from '../../routing/navigationGuard';
import { routePath, type AppRoute } from '../../routing/routes';

const record = corpus.cases[0]!.response.body as unknown as EventWorkerProfileRecord;
const profilesRoute = { url: '/profiles/event-workers', state: null };

function reloadIsPrevented() {
  return !fireEvent(window, new Event('beforeunload', { cancelable: true }));
}

it('protects an unsaved worker draft until the user confirms leaving', async () => {
  const user = userEvent.setup();
  const leave = vi.fn();
  const onNavigate = (route: AppRoute) =>
    requestNavigation({ url: routePath(route), state: null }, leave);
  const view = render(
    <EventWorkerEditor
      client={{ create: vi.fn(), get: vi.fn(), update: vi.fn(), retire: vi.fn() }}
      profiles={creationClient()}
      profileId="new"
      viewerId="owner"
      onNavigate={onNavigate}
    />,
  );
  expect(reloadIsPrevented()).toBe(false);
  const name = screen.getByRole('textbox', { name: 'Name' });
  await user.type(name, 'Unsaved worker');
  expect(reloadIsPrevented()).toBe(true);

  await user.click(screen.getByRole('button', { name: 'Back to profiles' }));
  expect(leave).not.toHaveBeenCalled();
  await user.click(await screen.findByRole('button', { name: 'Stay' }));
  expect(name).toHaveValue('Unsaved worker');

  await user.click(screen.getByRole('button', { name: 'Back to profiles' }));
  await user.click(await screen.findByRole('button', { name: 'Leave without saving' }));
  expect(leave).toHaveBeenCalledOnce();
  view.unmount();
  expect(reloadIsPrevented()).toBe(false);
});

it('retains the original creation across navigation and reload, without replaying it until requested', async () => {
  const user = userEvent.setup();
  const create = vi
    .fn()
    .mockRejectedValueOnce(new TypeError('lost response'))
    .mockResolvedValue(record);
  const client = { create, get: vi.fn(), update: vi.fn(), retire: vi.fn() };
  const navigated = vi.fn();
  const onNavigate = (route: AppRoute) =>
    requestNavigation({ url: routePath(route), state: null }, () => navigated(route));
  const profiles = creationClient();
  const element = (
    <EventWorkerEditor
      client={client}
      profiles={profiles}
      profileId="new"
      viewerId="owner"
      onNavigate={onNavigate}
    />
  );
  const view = render(element);
  fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Research worker' } });
  for (const profile of [CREATION_SANDBOX, CREATION_WORKSPACE, CREATION_AGENT]) {
    await user.click(
      await screen.findByRole('button', { name: `Select ${profile.name} Version 1` }),
    );
  }
  await user.click(screen.getByRole('button', { name: 'Create worker profile' }));
  await screen.findByRole('button', { name: 'Retry the same save' });
  expect(screen.getByLabelText('Name')).toBeDisabled();
  expect(needsNavigationConfirmation(profilesRoute)).toBe(true);
  view.unmount();
  render(element);
  expect(create).toHaveBeenCalledTimes(1);
  expect(screen.getByLabelText('Name')).toHaveValue('Research worker');
  await user.click(screen.getByRole('button', { name: 'Retry the same save' }));
  await waitFor(() =>
    expect(navigated).toHaveBeenCalledWith({ kind: 'event_worker_profile', profileId: record.id }),
  );
  expect(needsNavigationConfirmation(profilesRoute)).toBe(false);
  const [originalBody, originalOptions] = create.mock.calls[0]!;
  const [retriedBody, retriedOptions] = create.mock.calls[1]!;
  expect(retriedBody).toEqual(originalBody);
  expect(retriedOptions.idempotencyKey).toBe(originalOptions.idempotencyKey);
  expect(retriedOptions.signal).toBeInstanceOf(AbortSignal);
  expect(retriedOptions.signal).not.toBe(originalOptions.signal);
  expect(sessionStorage.length).toBe(0);
});

it('shows and retires a saved worker even when its source catalogue entries were removed', async () => {
  const user = userEvent.setup();
  const client = {
    create: vi.fn(),
    get: vi.fn().mockResolvedValue(record),
    update: vi.fn(),
    retire: vi.fn().mockResolvedValue(record),
  };
  const onNavigate = vi.fn();
  render(
    <EventWorkerEditor
      client={client}
      profiles={creationClient({
        readProfile: async () => {
          throw new Error('removed');
        },
      })}
      profileId={record.id}
      viewerId="owner"
      onNavigate={onNavigate}
    />,
  );
  await screen.findByText(/Some source profiles are unavailable/);
  expect(screen.getByLabelText('Name')).toHaveValue(record.source.name);
  await user.click(screen.getByRole('button', { name: 'Save new revision' }));
  const sandbox = await screen.findByRole('region', { name: 'Sandbox environment' });
  expect(sandbox).toHaveAccessibleDescription('Select a published profile revision.');
  expect(sandbox).toHaveFocus();
  expect(client.update).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Retire profile' }));
  await user.click(screen.getByRole('button', { name: 'Confirm retirement' }));
  expect(client.retire).toHaveBeenCalledWith(record.id, record.revision, {
    signal: expect.any(AbortSignal),
  });
  expect(onNavigate).toHaveBeenCalledWith({ kind: 'event_worker_profiles' });
});

it('announces metadata and nested policy failures before sending a write', async () => {
  const user = userEvent.setup();
  const client = { create: vi.fn(), get: vi.fn(), update: vi.fn(), retire: vi.fn() };
  render(
    <EventWorkerEditor
      client={client}
      profiles={creationClient()}
      profileId="new"
      viewerId="owner"
      onNavigate={vi.fn()}
    />,
  );
  const name = screen.getByRole('textbox', { name: 'Name' });
  fireEvent.change(name, { target: { value: 'é'.repeat(41) } });
  await user.click(screen.getByRole('button', { name: 'Create worker profile' }));
  await waitFor(() => expect(name).toHaveFocus());
  expect(name).toHaveAccessibleDescription(/up to 80 bytes/);
  for (const title of ['Sandbox environment', 'Workspace', 'Agent configuration']) {
    expect(screen.getByRole('region', { name: title })).toHaveAccessibleDescription(
      'Select a published profile revision.',
    );
  }
  expect(client.create).not.toHaveBeenCalled();
});

it('requires reloading a saved revision after a conflict', async () => {
  const user = userEvent.setup();
  const latest = {
    ...record,
    revision: record.revision + 1,
    source: { ...record.source, name: 'Latest worker' },
  };
  const client = {
    create: vi.fn(),
    get: vi.fn().mockResolvedValueOnce(record).mockResolvedValueOnce(latest),
    update: vi
      .fn()
      .mockRejectedValueOnce(new ApiError(409, 'Revision conflict'))
      .mockResolvedValueOnce(latest),
    retire: vi.fn(),
  };
  const onNavigate = vi.fn();
  render(
    <EventWorkerEditor
      client={client}
      profiles={creationClient()}
      profileId={record.id}
      viewerId="owner"
      onNavigate={onNavigate}
    />,
  );
  await screen.findByText(new RegExp(`Saved revision ${record.revision}`));
  const name = screen.getByRole('textbox', { name: 'Name' });
  await user.clear(name);
  await user.type(name, 'My worker');
  await user.click(screen.getByRole('button', { name: 'Save new revision' }));
  const reload = await screen.findByRole('button', { name: 'Reload saved profile' });
  expect(name).toHaveValue('My worker');
  expect(screen.getByRole('button', { name: 'Save new revision' })).toBeDisabled();
  await user.click(reload);
  await waitFor(() => expect(name).toHaveValue('Latest worker'));
  await user.click(screen.getByRole('button', { name: 'Save new revision' }));
  await waitFor(() => expect(onNavigate).toHaveBeenCalledOnce());
  expect(client.update.mock.calls.map((call) => call[1])).toEqual([
    record.revision,
    latest.revision,
  ]);
});

it('keeps edits when reload fails and resets them on a successful reload of equal saved values', async () => {
  const user = userEvent.setup();
  const client = {
    create: vi.fn(),
    get: vi
      .fn()
      .mockResolvedValueOnce(record)
      .mockRejectedValueOnce(new ApiError(503, 'Reload temporarily unavailable'))
      .mockResolvedValue(record),
    update: vi.fn().mockRejectedValueOnce(new ApiError(409, 'Revision conflict')),
    retire: vi.fn(),
  };
  render(
    <EventWorkerEditor
      client={client}
      profiles={creationClient()}
      profileId={record.id}
      viewerId="owner"
      onNavigate={vi.fn()}
    />,
  );
  const name = await screen.findByRole('textbox', { name: 'Name' });
  await user.clear(name);
  await user.type(name, 'My worker');
  await user.click(screen.getByRole('button', { name: 'Save new revision' }));

  expect(reloadIsPrevented()).toBe(true);
  await user.click(await screen.findByRole('button', { name: 'Reload saved profile' }));
  await screen.findByText('Reload temporarily unavailable');
  expect(name).toHaveValue('My worker');
  expect(screen.getByRole('button', { name: 'Save new revision' })).toBeDisabled();

  await user.click(screen.getByRole('button', { name: 'Reload saved profile' }));
  await waitFor(() => expect(name).toHaveValue(record.source.name));
  expect(client.get).toHaveBeenCalledTimes(3);
  expect(reloadIsPrevented()).toBe(false);
  expect(screen.getByRole('button', { name: 'Save new revision' })).toBeEnabled();
});

it('keeps a delayed save and its recovery scoped to the viewer who started it', async () => {
  const user = userEvent.setup();
  let complete!: (value: EventWorkerProfileRecord) => void;
  const create = vi.fn(
    () =>
      new Promise<EventWorkerProfileRecord>((resolve) => {
        complete = resolve;
      }),
  );
  const client = { create, get: vi.fn(), update: vi.fn(), retire: vi.fn() };
  const onNavigate = vi.fn();
  const profiles = creationClient();
  const editor = (viewerId: string) => (
    <EventWorkerEditor
      client={client}
      profiles={profiles}
      profileId="new"
      viewerId={viewerId}
      onNavigate={onNavigate}
    />
  );
  const view = render(editor('first-owner'));
  await user.type(screen.getByRole('textbox', { name: 'Name' }), 'First worker');
  for (const profile of [CREATION_SANDBOX, CREATION_WORKSPACE, CREATION_AGENT]) {
    await user.click(
      await screen.findByRole('button', { name: `Select ${profile.name} Version 1` }),
    );
  }
  await user.click(screen.getByRole('button', { name: 'Create worker profile' }));
  await waitFor(() => expect(create).toHaveBeenCalledOnce());
  view.rerender(editor('second-owner'));
  await act(async () => complete(record));
  expect(onNavigate).not.toHaveBeenCalled();
  expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue('');
  view.rerender(editor('first-owner'));
  expect(screen.getByRole('button', { name: 'Retry the same save' })).toBeEnabled();
  expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue('First worker');
});

it('preserves the dirty fields and revision basis until the owner explicitly reloads', async () => {
  const user = userEvent.setup();
  const latest = {
    ...record,
    revision: record.revision + 1,
    source: { ...record.source, name: 'Background worker' },
  };
  const client = {
    create: vi.fn(),
    get: vi.fn().mockResolvedValueOnce(record).mockResolvedValue(latest),
    update: vi.fn().mockResolvedValue(latest),
    retire: vi.fn(),
  };
  const { queryClient } = renderWithQueryClient(
    <EventWorkerEditor
      client={client}
      profiles={creationClient()}
      profileId={record.id}
      viewerId="owner"
      onNavigate={vi.fn()}
    />,
  );
  const name = await screen.findByRole('textbox', { name: 'Name' });
  await waitFor(() => expect(name).toHaveValue(record.source.name));
  await user.clear(name);
  await user.type(name, 'Unsaved worker');
  expect(name).toHaveValue('Unsaved worker');

  await act(() => queryClient.invalidateQueries());
  const reload = await screen.findByRole('button', { name: 'Reload saved profile' });
  expect(name).toHaveValue('Unsaved worker');
  expect(reloadIsPrevented()).toBe(true);
  expect(screen.getByText(new RegExp(`Saved revision ${record.revision} ·`))).toBeVisible();
  expect(screen.getByRole('button', { name: 'Save new revision' })).toBeDisabled();
  expect(client.update).not.toHaveBeenCalled();

  await user.click(reload);
  await waitFor(() => expect(name).toHaveValue('Background worker'));
  await user.click(screen.getByRole('button', { name: 'Save new revision' }));
  await waitFor(() =>
    expect(client.update).toHaveBeenCalledExactlyOnceWith(
      record.id,
      latest.revision,
      expect.objectContaining({ name: 'Background worker' }),
      expect.objectContaining({ signal: expect.any(AbortSignal) }),
    ),
  );
});

it('retries an uncertain save with its original draft and revision after a background read', async () => {
  const user = userEvent.setup();
  const latest = {
    ...record,
    revision: record.revision + 1,
    source: { ...record.source, name: 'Background worker' },
  };
  const client = {
    create: vi.fn(),
    get: vi.fn().mockResolvedValueOnce(record).mockResolvedValue(latest),
    update: vi.fn().mockRejectedValueOnce(new TypeError('Lost response')).mockResolvedValue(latest),
    retire: vi.fn(),
  };
  const { queryClient } = renderWithQueryClient(
    <EventWorkerEditor
      client={client}
      profiles={creationClient()}
      profileId={record.id}
      viewerId="owner"
      onNavigate={vi.fn()}
    />,
  );
  const name = await screen.findByRole('textbox', { name: 'Name' });
  await waitFor(() => expect(name).toHaveValue(record.source.name));
  await user.clear(name);
  await user.type(name, 'Retained worker');
  await user.click(screen.getByRole('button', { name: 'Save new revision' }));
  const retry = await screen.findByRole('button', { name: 'Retry the same save' });

  await act(() => queryClient.invalidateQueries());
  expect(name).toHaveValue('Retained worker');
  expect(screen.getByText(new RegExp(`Saved revision ${record.revision} ·`))).toBeVisible();
  await user.click(retry);
  await waitFor(() => expect(client.update).toHaveBeenCalledTimes(2));
  const [original, replay] = client.update.mock.calls;
  expect(original?.slice(0, 3)).toEqual([
    record.id,
    record.revision,
    expect.objectContaining({ name: 'Retained worker' }),
  ]);
  expect(replay?.slice(0, 3)).toEqual(original?.slice(0, 3));
});

it('cancels source hydration when the viewer changes and ignores late choices', async () => {
  const replacement = { ...record, source: { ...record.source, name: 'Current worker' } };
  const client = {
    create: vi.fn(),
    get: vi.fn().mockResolvedValueOnce(record).mockResolvedValueOnce(replacement),
    update: vi.fn(),
    retire: vi.fn(),
  };
  const existing = creationClient().readProfile;
  const completeOld: (() => void)[] = [];
  const firstSignals: AbortSignal[] = [];
  const profiles = creationClient({
    readProfile: async (kind, input, options) => {
      if (firstSignals.length < 3) {
        firstSignals.push(options!.signal!);
        await new Promise<void>((resolve) => completeOld.push(resolve));
      }
      return existing(kind, input, options);
    },
  });
  const onNavigate = vi.fn();
  const editor = (viewerId: string) => (
    <EventWorkerEditor
      client={client}
      profiles={profiles}
      profileId={record.id}
      viewerId={viewerId}
      onNavigate={onNavigate}
    />
  );
  const view = render(editor('first-owner'));
  await waitFor(() => expect(firstSignals).toHaveLength(3));
  view.rerender(editor('second-owner'));
  expect(firstSignals.every((signal) => signal.aborted)).toBe(true);
  await waitFor(() => expect(screen.getByLabelText('Name')).toHaveValue('Current worker'));
  await act(async () => completeOld.forEach((complete) => complete()));
  expect(screen.getByLabelText('Name')).toHaveValue('Current worker');
  expect(client.update).not.toHaveBeenCalled();
});

it('waits for permission on a denied worker lookup and reloads before reading its source references', async () => {
  const get = vi
    .fn()
    .mockRejectedValueOnce(new ApiError(403, 'Worker unavailable'))
    .mockResolvedValueOnce(record);
  const profiles = creationClient();
  const lookup = vi.spyOn(profiles, 'readProfile');
  render(
    <EventWorkerEditor
      client={{ create: vi.fn(), get, update: vi.fn(), retire: vi.fn() }}
      profiles={profiles}
      profileId={record.id}
      viewerId="owner"
      onNavigate={vi.fn()}
    />,
  );
  await waitFor(() => expect(screen.queryByLabelText('Name')).not.toBeInTheDocument());
  await waitFor(() => expect(get).toHaveBeenCalledOnce());
  expect(lookup).not.toHaveBeenCalled();
  await userEvent.click(await screen.findByRole('button', { name: 'Try again' }));
  await waitFor(() => expect(screen.getByLabelText('Name')).toHaveValue(record.source.name));
  expect(get.mock.calls.map(([id]) => id)).toEqual([record.id, record.id]);
  expect(lookup).toHaveBeenCalledTimes(3);
});
