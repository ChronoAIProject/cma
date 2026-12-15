import { selectTaskTemplate } from '../test/taskTemplateSelection';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import { createRestWebClient } from '../api/rest';
import { TaskHome } from './TaskHome';
import { CreationFlow } from './CreationFlow';
import { creationClient } from '../test/creation';
import { taskClient } from '../test/taskHomeTestSupport';
import { AVAILABLE_CAPACITY } from '../test/capacity';

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sessionStorage.clear();
});

it('keeps ordinary tasks available when the service does not support repository tasks', async () => {
  render(
    <TaskHome
      client={taskClient(vi.fn(), false)}
      viewerId="owner"
      canCreateSandbox
      onCreated={() => {}}
    />,
  );
  fireEvent.change(screen.getByLabelText('Your task'), { target: { value: 'An ordinary task' } });
  await waitFor(() => expect(screen.getByRole('button', { name: 'Start task' })).toBeEnabled());
  expect(screen.queryByRole('button', { name: 'Add git repo' })).not.toBeInTheDocument();
  expect(
    screen.queryByText('Repository tasks are unavailable on this service.'),
  ).not.toBeInTheDocument();
  expect(screen.queryByLabelText('GitHub repository')).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Start task' })).toBeEnabled();
});

it.each([
  ['blank', ' \n ', true, 'Describe a task before starting.'],
  ['UTF-8 byte limit', '你'.repeat(87382), true, 'Your task exceeds the 262144-byte limit.'],
  ['permission', 'Compare tools', false, ''],
])(
  'does not admit a task with invalid %s and explains why',
  async (_name, text, permitted, error) => {
    const transport = vi.fn<typeof fetch>();
    vi.stubGlobal('fetch', transport);
    const client = taskClient(transport);
    render(
      <TaskHome
        client={client}
        viewerId="owner"
        canCreateSandbox={Boolean(permitted)}
        onCreated={() => {}}
      />,
    );
    const input = screen.getByLabelText('Your task');
    if (permitted) {
      fireEvent.change(input, { target: { value: 'A valid task' } });
      await waitFor(() => expect(screen.getByRole('button', { name: 'Start task' })).toBeEnabled());
    }
    fireEvent.change(input, { target: { value: text } });
    if (_name === 'blank') {
      expect(screen.getByRole('button', { name: 'Start task' })).toBeDisabled();
      fireEvent.submit(screen.getByLabelText('Your task').closest('form')!);
    } else fireEvent.click(screen.getByRole('button', { name: 'Start task' }));
    if (error) expect(screen.getByRole('alert')).toHaveTextContent(error);
    else expect(screen.getByRole('button', { name: 'Start task' })).toBeDisabled();
    expect(transport).not.toHaveBeenCalled();
  },
);

it('explains that an older service cannot start tasks without silently creating an empty Agent', async () => {
  const writes: string[] = [];
  const transport = vi.fn<typeof fetch>(async (input, options) => {
    if (options?.method === 'POST') writes.push(String(input));
    return Response.json({
      openapi: '3.1.0',
      info: { title: 'CMA', version: '1' },
      paths: {},
      components: {
        schemas: { AgentLifecycleCreateRequest: { properties: { name: { type: 'string' } } } },
      },
    });
  });
  vi.stubGlobal('fetch', transport);
  const client = createRestWebClient(createClient({ fetch: transport }));
  render(<TaskHome client={client} viewerId="owner" canCreateSandbox onCreated={() => {}} />);
  await waitFor(() => expect(transport).toHaveBeenCalled());
  fireEvent.change(screen.getByLabelText('Your task'), { target: { value: 'Preserve this task' } });
  fireEvent.submit(screen.getByLabelText('Your task').closest('form')!);
  expect(
    screen.queryByText('Task creation is unavailable on this service.'),
  ).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Start task' })).toBeDisabled();
  expect(writes).toEqual([]);
});

it('opens ordinary contextual creation as editable task templates without admitting work', async () => {
  const transport = vi.fn<typeof fetch>();
  const client = taskClient(transport);
  render(
    <CreationFlow
      request={{ kind: 'new_agent', workspaceId: 'workspace-owned' }}
      viewerId="owner"
      client={client}
      catalog={creationClient()}
      canCreateSandbox={false}
      onClose={() => {}}
      onCreated={() => {}}
      onChanged={() => {}}
    />,
  );
  expect(screen.getByLabelText('Your task')).toHaveValue('');
  expect(screen.getByText('Creating in Workspace workspace-owned')).toBeVisible();
  selectTaskTemplate('Research a topic');
  expect(screen.getByLabelText('Topic')).toHaveValue('');
  await waitFor(() => expect(screen.getByLabelText('Topic')).toHaveFocus());
  await waitFor(() =>
    expect(screen.queryByText('Checking task creation…')).not.toBeInTheDocument(),
  );
  expect(transport).not.toHaveBeenCalled();
});

it('announces pending capacity without adding a row in front of the composer controls', async () => {
  let accept!: (value: typeof AVAILABLE_CAPACITY) => void;
  const client = {
    ...taskClient(vi.fn(), false),
    readSandboxCapacity: () =>
      new Promise<typeof AVAILABLE_CAPACITY>((resolve) => {
        accept = resolve;
      }),
  };
  render(<TaskHome client={client} viewerId="owner" canCreateSandbox onCreated={() => {}} />);
  const input = screen.getByLabelText('Your task');
  fireEvent.change(input, { target: { value: 'Keep this task' } });
  expect(screen.getByText('Checking Sandbox capacity…')).toHaveClass('sr-only');
  const submit = screen.getByRole('button', { name: 'Start task' });
  expect(submit).toBeDisabled();
  await act(async () => {});
  await act(async () => accept(AVAILABLE_CAPACITY));
  await waitFor(() => expect(submit).toBeEnabled());
  expect(screen.queryByText('Checking Sandbox capacity…')).not.toBeInTheDocument();
  expect(input).toHaveValue('Keep this task');
});
