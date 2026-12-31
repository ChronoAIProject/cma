import { ApiError, type SandboxCapacity } from '@cma/client';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { CmaWebClient } from '../api/client';
import { AuthContextProvider } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import type { AuthProvider, AuthState } from '../auth/types';
import { QueryIdentityProvider, ReadRuntimeProvider } from '../data/QueryIdentityProvider';
import { bindAuthRuntime, createReadRuntime } from '../data/readRuntime';
import { deferred } from '../data/testing/deferred.test-support';
import { agentClient } from '../test/agent';
import { AVAILABLE_CAPACITY } from '../test/capacity';
import { returnToVisiblePage } from '../test/foreground';
import { taskExperience } from '../test/taskExperience';
import { TaskHome } from './TaskHome';

const account: AuthState = {
  status: 'authenticated',
  user: { id: 'owner', handle: 'owner', capabilities: [], visitor: false },
};
type PolicyRead = NonNullable<CmaWebClient['taskExperience']>['read'];

afterEach(() => {
  sessionStorage.clear();
  vi.restoreAllMocks();
});

it.each(['allowed', 'disabled', 'denied', 'unavailable', 'wrong owner'])(
  'keeps the same draft and blocks every submit path through a held policy check ending %s',
  async (outcome) => {
    const current = vi.fn<AuthProvider['current']>().mockResolvedValue(account);
    const provider = { current, signIn: vi.fn(), signOut: vi.fn() };
    const runtime = createReadRuntime();
    bindAuthRuntime(provider, runtime);
    const policy = deferred<Awaited<ReturnType<PolicyRead>>>();
    const read = vi
      .fn<PolicyRead>()
      .mockImplementationOnce((options) => taskExperience('owner').read(options))
      .mockReturnValueOnce(policy.promise);
    const create = vi.fn();
    const client = agentClient({
      taskExperience: { read },
      readTaskCreationSupport: async () => true,
      readSandboxCapacity: async () => AVAILABLE_CAPACITY,
      createAgentLifecycle: create,
    });
    render(
      <ReadRuntimeProvider runtime={runtime}>
        <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
          <QueryIdentityProvider epoch={1}>
            <TaskHome client={client} viewerId="owner" canCreateSandbox onCreated={vi.fn()} />
          </QueryIdentityProvider>
        </AuthContextProvider>
      </ReadRuntimeProvider>,
    );
    const input = screen.getByRole('textbox', { name: 'Your task' });
    const button = screen.getByRole('button', { name: 'Start task' });
    fireEvent.change(input, { target: { value: 'Keep the exact task draft' } });
    await waitFor(() => expect(button).toBeEnabled());
    const authority = deferred<AuthState>();
    current.mockReturnValueOnce(authority.promise);
    await returnToVisiblePage();
    const trySubmit = () => {
      expect(button).toBeDisabled();
      expect(input).toHaveValue('Keep the exact task draft');
      expect(screen.queryByRole('button', { name: 'New agent' })).not.toBeInTheDocument();
      fireEvent.click(button);
      fireEvent.keyDown(input, { key: 'Enter' });
      fireEvent.keyDown(input, { key: 'Enter', ctrlKey: true });
      fireEvent.submit(input.closest('form')!);
      expect(create).not.toHaveBeenCalled();
    };
    trySubmit();
    expect(read).toHaveBeenCalledOnce();
    await act(async () => authority.resolve(account));
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    trySubmit();
    if (outcome === 'denied' || outcome === 'unavailable')
      await act(async () =>
        policy.reject(new ApiError(outcome === 'denied' ? 403 : 503, 'Failed')),
      );
    else {
      const value = await taskExperience(
        outcome === 'wrong owner' ? 'other' : 'owner',
        outcome !== 'disabled',
      ).read();
      await act(async () => policy.resolve(value));
    }
    if (outcome === 'allowed') expect(button).toBeEnabled();
    else expect(button).toBeDisabled();
    expect(input).toHaveValue('Keep the exact task draft');
    expect(create).not.toHaveBeenCalled();
  },
);

it('rechecks current policy after a capacity await even without a bound account runtime', async () => {
  const now = Date.now();
  const clock = vi.spyOn(Date, 'now').mockReturnValue(now);
  const capacity = deferred<SandboxCapacity>();
  const policy = deferred<Awaited<ReturnType<PolicyRead>>>();
  const readCapacity = vi
    .fn()
    .mockResolvedValueOnce(AVAILABLE_CAPACITY)
    .mockReturnValue(capacity.promise);
  const read = vi
    .fn<PolicyRead>()
    .mockImplementationOnce((options) => taskExperience('owner').read(options))
    .mockReturnValueOnce(policy.promise);
  const create = vi.fn();
  const client = agentClient({
    taskExperience: { read },
    readTaskCreationSupport: async () => true,
    readSandboxCapacity: readCapacity,
    createAgentLifecycle: create,
  });
  render(<TaskHome client={client} viewerId="owner" canCreateSandbox onCreated={vi.fn()} />);
  const input = screen.getByRole('textbox', { name: 'Your task' });
  const button = screen.getByRole('button', { name: 'Start task' });
  fireEvent.change(input, { target: { value: 'Keep the pending task' } });
  await waitFor(() => expect(button).toBeEnabled());
  clock.mockReturnValue(now + 10_001);
  fireEvent.click(button);
  await waitFor(() => expect(readCapacity).toHaveBeenCalledTimes(2));
  await act(async () => fireEvent.focus(window));
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  await act(async () => capacity.resolve(AVAILABLE_CAPACITY));
  expect(create).not.toHaveBeenCalled();
  expect(button).toBeDisabled();
  expect(input).toHaveValue('Keep the pending task');
  const admitted = await taskExperience('owner').read();
  await act(async () => policy.resolve(admitted));
  expect(button).toBeEnabled();
  expect(create).not.toHaveBeenCalled();
});
