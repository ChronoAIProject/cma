import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError, type AgentEnvironment } from '@cma/client';
import type { ReadOptions } from '../api/client';
import { CmaClientProvider } from '../api/context';
import type { AgentFilesClient } from '../api/agentFiles';
import { agentClient, AGENT_DETAIL } from '../test/agent';
import { AgentSidePanel } from './AgentSidePanel';
import { AgentComputerObservation } from './environment/observation';
import {
  available,
  currentTab,
  environment,
  files,
  panel,
  unavailable,
} from './AgentSidePanel.availability.fixture';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('withdraws file IO on 403 and distinguishes denial from a transient read failure', async () => {
  const fileClient = files(
    vi
      .fn()
      .mockResolvedValueOnce({ ...environment, files: available })
      .mockRejectedValue(new ApiError(403, 'Private refusal detail')),
  );
  const client = agentClient({ files: fileClient });
  const view = render(panel(client));
  await act(async () => {});
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  fireEvent.focus(window);
  await act(async () => {});
  expect(currentTab().getByText('File access is unavailable.')).toBeVisible();
  expect(currentTab().queryByText('We couldn’t check file availability.')).not.toBeInTheDocument();
  expect(screen.queryByText('Private refusal detail')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'New file' })).not.toBeInTheDocument();
  view.rerender(panel(client, 'activity'));
  expect(currentTab().queryByText('capability-proof', { exact: true })).not.toBeInTheDocument();
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  expect(fileClient.read).not.toHaveBeenCalled();
  expect(fileClient.write).not.toHaveBeenCalled();
});

it('waits while hidden and ignores a timed-out old incarnation after recovery', async () => {
  vi.useFakeTimers();
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
  let resolve!: (value: AgentEnvironment) => void;
  const fileClient = files(
    vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise<AgentEnvironment>((done) => {
            resolve = done;
          }),
      )
      .mockResolvedValue({ ...environment, runtime_incarnation: 'boot-new', files: available }),
  );
  render(panel(agentClient({ files: fileClient })));
  await act(() => vi.advanceTimersByTimeAsync(15_000));
  expect(fileClient.list).not.toHaveBeenCalled();
  visibility.mockReturnValue('hidden');
  fireEvent(document, new Event('visibilitychange'));
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  expect(fileClient.environment).toHaveBeenCalledTimes(1);
  expect(fileClient.list).not.toHaveBeenCalled();
  visibility.mockReturnValue('visible');
  fireEvent(document, new Event('visibilitychange'));
  fireEvent.focus(window);
  await act(async () => {});
  expect(fileClient.environment).toHaveBeenCalledTimes(2);
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  await act(async () => resolve({ ...environment, runtime_incarnation: 'boot-old' }));
  expect(
    currentTab().queryByText('Files is not supported by this environment.'),
  ).not.toBeInTheDocument();
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  expect(fileClient.write).not.toHaveBeenCalled();
});
it('review 4221 preserves an in-flight listing on a direct transient refresh failure', async () => {
  let finishListing!: (entries: Awaited<ReturnType<AgentFilesClient['list']>>) => void;
  const client = files(
    vi
      .fn()
      .mockResolvedValueOnce({ ...environment, files: available })
      .mockRejectedValueOnce(new ApiError(503, 'Runtime unavailable'))
      .mockResolvedValueOnce({ ...environment, files: available }),
  );
  const list = vi.fn<AgentFilesClient['list']>(
    () => new Promise((resolve) => (finishListing = resolve)),
  );
  render(panel(agentClient({ files: { ...client, list } })));
  await act(async () => {});
  expect(list).toHaveBeenCalledTimes(1);
  const signal = list.mock.calls[0]?.[2]?.signal;
  expect(signal?.aborted).toBe(false);
  fireEvent.focus(window);
  await act(async () => {});
  expect(client.environment).toHaveBeenCalledTimes(2);
  expect(list).toHaveBeenCalledTimes(1);
  expect(signal?.aborted).toBe(false);
  expect(currentTab().queryByRole('button', { name: 'New file' })).toBeNull();

  await act(async () =>
    finishListing([
      {
        path: '/home/retained.txt',
        name: 'retained.txt',
        kind: 'file',
        size_bytes: 1,
        hidden: false,
      },
    ]),
  );
  fireEvent.focus(window);
  await act(async () => {});
  expect(currentTab().getByText('retained.txt')).toBeVisible();
  expect(list).toHaveBeenCalledTimes(1);
});

it('review 4221 preserves read-only file controls when a refresh fails', async () => {
  const client = files(
    vi
      .fn()
      .mockResolvedValueOnce({
        ...environment,
        files: { ...available, writable: false },
      })
      .mockRejectedValueOnce(new ApiError(503, 'Runtime unavailable')),
  );
  render(panel(agentClient({ files: client })));
  await act(async () => {});
  expect(currentTab().queryByRole('button', { name: 'New file' })).toBeNull();
  fireEvent.focus(window);
  await act(async () => {});
  expect(client.environment).toHaveBeenCalledTimes(2);
  expect(currentTab().queryByRole('button', { name: 'New file' })).toBeNull();
});

it('review 4221 preserves the listing across a same-scope refresh that enters loading before 503', async () => {
  vi.useFakeTimers();
  let reject!: (error: Error) => void;
  const client = files(
    vi
      .fn()
      .mockResolvedValueOnce({
        ...environment,
        revalidate_at: new Date(Date.now() + 1000).toISOString(),
        files: available,
      })
      .mockImplementationOnce(
        () =>
          new Promise((_, fail) => {
            reject = fail;
          }),
      ),
  );
  client.list.mockImplementationOnce(() => new Promise(() => {}));
  render(panel(agentClient({ files: client })));
  await act(async () => {});
  expect(client.list).toHaveBeenCalledTimes(1);
  const signal = (client.list.mock.calls[0] as unknown as [string, string, ReadOptions])[2].signal;
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(client.environment).toHaveBeenCalledTimes(2);
  await act(async () => reject(new ApiError(503, 'Runtime unavailable')));
  expect(signal?.aborted).toBe(false);
  expect(client.list).toHaveBeenCalledTimes(1);
});

it.each([
  ['HTTP 403', new ApiError(403, 'Access denied')],
  [
    'confirmed forbidden feature',
    { ...environment, files: { ...unavailable, state: 'forbidden' as const } },
  ],
])('review 4221 cancels an in-flight listing on %s', async (_label, denied) => {
  const read = vi
    .fn()
    .mockResolvedValueOnce({ ...environment, files: available })
    .mockImplementationOnce(async () => {
      if (denied instanceof ApiError) throw denied;
      return denied;
    });
  const fileClient = files(read);
  fileClient.list.mockImplementationOnce(() => new Promise(() => {}));
  render(panel(agentClient({ files: fileClient })));
  await act(async () => {});
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  const request = (fileClient.list.mock.calls[0] as unknown as [string, string, ReadOptions])[2]
    .signal;
  expect(request?.aborted).toBe(false);
  fireEvent.focus(window);
  await act(async () => {});
  expect(fileClient.environment).toHaveBeenCalledTimes(2);
  expect(request?.aborted).toBe(true);
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  expect(currentTab().queryByRole('button', { name: 'New file' })).toBeNull();
});

it('review 4221 drops the old listing when the runtime incarnation changes', async () => {
  let completeNewEnvironment!: (value: AgentEnvironment) => void;
  const fileClient = files(
    vi
      .fn()
      .mockResolvedValueOnce({ ...environment, files: available })
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            completeNewEnvironment = resolve;
          }),
      ),
  );
  fileClient.list.mockImplementationOnce(() => new Promise(() => {}));
  const client = agentClient({ files: fileClient });
  const view = render(panel(client));
  await act(async () => {});
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  const request = (fileClient.list.mock.calls[0] as unknown as [string, string, ReadOptions])[2]
    .signal;
  expect(request?.aborted).toBe(false);
  view.rerender(panel(client, 'files', false, { runtimeVersion: 'runtime-b' }));
  await act(async () => {});
  expect(request?.aborted).toBe(true);
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  await act(async () => completeNewEnvironment({ ...environment, files: available }));
  expect(fileClient.list).toHaveBeenCalledTimes(2);
});

it('review 4221 cancels the old Runtime listing with stable props on an incarnation change', async () => {
  let completeNewEnvironment!: (value: AgentEnvironment) => void;
  const fileClient = files(
    vi
      .fn()
      .mockResolvedValueOnce({ ...environment, files: available })
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            completeNewEnvironment = resolve;
          }),
      ),
  );
  fileClient.list.mockImplementationOnce(() => new Promise(() => {}));
  const client = agentClient({ files: fileClient });
  const onClose = vi.fn();
  const onAccessChanged = vi.fn();
  const observation = new AgentComputerObservation({
    client,
    subject: 'owner-a',
    agentId: 'agt_1',
  });
  const detail = { ...AGENT_DETAIL, id: 'agt_1', desktop: false };
  const view = (runtimeVersion: string) => (
    <CmaClientProvider client={client}>
      <AgentSidePanel
        agentId="agt_1"
        shared={false}
        viewerId="owner-a"
        observation={observation}
        panel="files"
        detail={detail}
        resourceAvailability={{ state: 'live', runtimeVersion }}
        onClose={onClose}
        onAccessChanged={onAccessChanged}
      />
    </CmaClientProvider>
  );
  const rendered = render(view('runtime-a'));
  await act(async () => {});
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  const request = (fileClient.list.mock.calls[0] as unknown as [string, string, ReadOptions])[2]
    .signal;
  expect(request?.aborted).toBe(false);
  rendered.rerender(view('runtime-b'));
  await act(async () => {});
  expect(fileClient.environment).toHaveBeenCalledTimes(2);
  expect(request?.aborted).toBe(true);
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  await act(async () => completeNewEnvironment({ ...environment, files: available }));
  expect(fileClient.list).toHaveBeenCalledTimes(2);
});

it('review 4221 preserves the legacy Files controls when the environment route returns 404', async () => {
  const fileClient = files(vi.fn().mockRejectedValueOnce(new ApiError(404, 'Not found')));
  render(panel(agentClient({ files: fileClient })));
  await act(async () => {});
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  expect(currentTab().getByRole('button', { name: 'New file' })).toBeEnabled();
});

it('review 4221 holds a confirmed denial while explicit environment retry is pending', async () => {
  let completeEnvironment!: (value: AgentEnvironment) => void;
  const fileClient = files(
    vi
      .fn()
      .mockResolvedValueOnce({ ...environment, files: available })
      .mockRejectedValueOnce(new ApiError(403, 'Access denied'))
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            completeEnvironment = resolve;
          }),
      ),
  );
  render(panel(agentClient({ files: fileClient })));
  await act(async () => {});
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  fireEvent.focus(window);
  await act(async () => {});
  expect(currentTab().getByText('File access is unavailable.')).toBeVisible();
  fireEvent.click(currentTab().getByRole('button', { name: 'Try again' }));
  await act(async () => {});
  expect(fileClient.environment).toHaveBeenCalledTimes(3);
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  await act(async () => completeEnvironment({ ...environment, files: available }));
  expect(fileClient.list).toHaveBeenCalledTimes(2);
});

it('review 4221 keeps a confirmed denial when its retry also fails transiently', async () => {
  const fileClient = files(
    vi
      .fn()
      .mockResolvedValueOnce({ ...environment, files: available })
      .mockRejectedValueOnce(new ApiError(403, 'Access denied'))
      .mockRejectedValueOnce(new ApiError(503, 'Runtime unavailable')),
  );
  render(panel(agentClient({ files: fileClient })));
  await act(async () => {});
  expect(fileClient.list).toHaveBeenCalledTimes(1);
  fireEvent.focus(window);
  await act(async () => {});
  expect(currentTab().getByText('File access is unavailable.')).toBeVisible();
  expect(fileClient.environment).toHaveBeenCalledTimes(2);
  fireEvent.click(currentTab().getByRole('button', { name: 'Try again' }));
  await act(async () => {});
  expect(fileClient.environment).toHaveBeenCalledTimes(3);
  expect(currentTab().getByText('File access is unavailable.')).toBeVisible();
  expect(currentTab().queryByText('We couldn’t check file availability.')).not.toBeInTheDocument();
  expect(fileClient.list).toHaveBeenCalledTimes(1);
});

it('replaces the pending Files tree when revalidation finds a new boot of the same image', async () => {
  vi.useFakeTimers();
  let finishEnvironment!: (value: AgentEnvironment) => void;
  let finishOldTree!: (value: Awaited<ReturnType<AgentFilesClient['list']>>) => void;
  const treeEntry = (name: string) => ({
    path: `/home/${name}`,
    name,
    kind: 'file' as const,
    size_bytes: 1,
    hidden: false,
  });
  const fileClient = files(
    vi
      .fn()
      .mockResolvedValueOnce({
        ...environment,
        files: available,
        runtime_incarnation: 'boot-one',
        revalidate_at: new Date(Date.now() + 1000).toISOString(),
      })
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finishEnvironment = resolve;
          }),
      ),
  );
  const list = vi
    .fn<AgentFilesClient['list']>()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishOldTree = resolve;
        }),
    )
    .mockResolvedValueOnce([treeEntry('current.txt')]);
  render(panel(agentClient({ files: { ...fileClient, list } })));
  await act(async () => {});
  expect(list).toHaveBeenCalledTimes(1);
  const oldSignal = list.mock.calls[0]?.[2]?.signal;

  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(fileClient.environment).toHaveBeenCalledTimes(2);
  expect(oldSignal?.aborted).toBe(false);
  expect(list).toHaveBeenCalledTimes(1);

  await act(async () =>
    finishEnvironment({ ...environment, files: available, runtime_incarnation: 'boot-two' }),
  );
  expect(oldSignal?.aborted).toBe(true);
  expect(list).toHaveBeenCalledTimes(2);
  await act(async () => finishOldTree([treeEntry('obsolete.txt')]));
  expect(currentTab().getByText('current.txt')).toBeVisible();
  expect(currentTab().queryByText('obsolete.txt')).toBeNull();
});
