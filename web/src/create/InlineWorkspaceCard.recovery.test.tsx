import '../test/connectedAccounts';
import { QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState, type ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { createRestWebClient } from '../api/rest';
import { createQueryClient } from '../data/queryClient';
import { SandboxWorkspaces } from '../sandbox/SandboxWorkspaces';
import { sandboxFixture } from '../test/hierarchy';
import {
  restTransport,
  WIRE_SANDBOX_DETAIL,
  WIRE_WORKSPACE,
  WIRE_WORKSPACE_DETAIL,
  WIRE_WORKSPACE_SUMMARY,
} from '../test/rest';
import { InlineWorkspaceCard } from './InlineWorkspaceCard';

type Transport = ReturnType<typeof restTransport>;

const READ_ONLY = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: false,
  deleteSandbox: false,
  removeWorkspace: false,
  stopAgent: false,
  deleteAgent: false,
  exportHistory: false,
};

function page(transport: Transport) {
  const cache = createQueryClient();
  const client = createRestWebClient(transport.sdk);
  return ({ children }: { readonly children: ReactNode }) => (
    <QueryClientProvider client={cache}>
      <CmaClientProvider client={client}>{children}</CmaClientProvider>
    </QueryClientProvider>
  );
}

function open(transport: Transport, onCreated: () => void) {
  render(<InlineWorkspaceCard sandboxId="sandbox-1" onCreated={onCreated} onClose={vi.fn()} />, {
    wrapper: page(transport),
  });
}

const writes = (transport: Transport) =>
  transport.fetch.mock.calls
    .filter(([, init]) => init?.method === 'POST')
    .map(([, init]) => ({
      key: new Headers(init?.headers).get('idempotency-key'),
      body: JSON.parse(String(init?.body)) as unknown,
    }));

it('keeps invalid Workspace names editable and sends only the corrected name', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  const onCreated = vi.fn();
  open(transport, onCreated);
  const name = screen.getByLabelText('Workspace name');
  const create = screen.getByRole('button', { name: 'Create workspace' });
  for (const invalid of [
    '示例 space & #',
    'a'.repeat(101),
    'a'.repeat(65),
    '.hidden',
    '-name',
    '_name',
    '  ',
  ]) {
    fireEvent.change(name, { target: { value: invalid } });
    fireEvent.blur(name);
    await user.click(create);
    expect(name).toHaveValue(invalid);
    expect(name).toBeEnabled();
    expect(name).toHaveAttribute('aria-invalid', 'true');
    expect(name).toHaveAccessibleDescription(/64 characters/);
    expect(create).toHaveAttribute('aria-disabled', 'true');
  }
  expect(transport.fetch).not.toHaveBeenCalled();
  transport.reply(WIRE_WORKSPACE, 201);
  const valid = `A._-${'b'.repeat(60)}`;
  fireEvent.change(name, { target: { value: `  ${valid}  ` } });
  expect(name).not.toHaveAttribute('aria-invalid');
  await user.click(create);
  await waitFor(() => expect(onCreated).toHaveBeenCalledOnce());
  const sent = writes(transport);
  expect(sent).toHaveLength(1);
  expect(sent[0]!.body).toEqual({
    source: { type: 'empty' },
    name: valid,
  });
});

const justNow = () => new Date().toISOString();

/** What the Sandbox and its Workspace say when somebody looks for the result. */
function look(transport: Transport, ...found: { name: string; created_at: string }[]) {
  transport.reply({
    ...WIRE_SANDBOX_DETAIL,
    workspaces: found.map(({ name }) => ({ ...WIRE_WORKSPACE_SUMMARY, name })),
  });
  for (const workspace of found) transport.reply({ ...WIRE_WORKSPACE_DETAIL, ...workspace });
}

const button = (name: string) => screen.getByRole('button', { name });

it('looks for a Workspace after a lost answer and sends no write request', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  transport.fetch.mockRejectedValueOnce(new TypeError('response lost'));
  const onCreated = vi.fn();
  open(transport, onCreated);
  await user.click(button('Create workspace'));
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'No answer arrived, so it is not clear whether the Workspace was created. Check the status before you try again.',
  );
  expect(screen.queryByRole('button', { name: /^Try again/ })).not.toBeInTheDocument();

  look(transport, { name: 'workspace', created_at: justNow() });
  await user.click(button('Check status: New Workspace'));
  await waitFor(() => expect(onCreated).toHaveBeenCalledOnce());
  expect(writes(transport)).toHaveLength(1);
});

it('repeats the same request if the server does not have it', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  transport.fetch.mockRejectedValueOnce(new TypeError('response lost'));
  const onCreated = vi.fn();
  open(transport, onCreated);
  const name = screen.getByLabelText('Workspace name');
  fireEvent.change(name, { target: { value: 'original-workspace' } });
  await user.click(button('Create workspace'));
  await screen.findByRole('alert');
  const isLocked = () => {
    expect(name).toBeDisabled();
    expect(button('Workspace source')).toBeDisabled();
    expect(button('Create workspace')).toHaveAttribute('aria-disabled', 'true');
  };
  isLocked();

  // An older Workspace with this name is not the result.
  look(transport, { name: 'original-workspace', created_at: '2026-01-01T00:00:00Z' });
  await user.click(button('Check status: New Workspace'));
  await waitFor(() =>
    expect(screen.getByRole('alert')).toHaveTextContent(
      'There is no sign yet that the Workspace was created. Trying again repeats the same request, so this cannot happen twice.',
    ),
  );
  isLocked();
  expect(writes(transport)).toHaveLength(1);

  // This refusal is about the second request only.
  transport.reply({ status: 403, code: 'forbidden', detail: 'Creation access refused' }, 403);
  await user.click(button('Try again: New Workspace'));
  await waitFor(() =>
    expect(screen.getByRole('alert')).toHaveTextContent(
      'You do not have permission to add a Workspace to this Sandbox. It is still not clear whether the Workspace was created.',
    ),
  );
  isLocked();
  expect(onCreated).not.toHaveBeenCalled();

  transport.reply(WIRE_WORKSPACE, 201);
  await user.click(button('Try again: New Workspace'));
  await waitFor(() => expect(onCreated).toHaveBeenCalledOnce());
  const sent = writes(transport);
  expect(sent).toHaveLength(3);
  expect(sent[0]!.key).toBeTruthy();
  expect(new Set(sent.map(({ key }) => key)).size).toBe(1);
  for (const { body } of sent)
    expect(body).toEqual({ source: { type: 'empty' }, name: 'original-workspace' });
});

it('does not take a removed Workspace for the new one', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  transport.fetch.mockRejectedValueOnce(new TypeError('response lost'));
  open(transport, vi.fn());
  await user.click(button('Create workspace'));
  await screen.findByRole('alert');
  transport.reply({
    ...WIRE_SANDBOX_DETAIL,
    workspaces: [{ ...WIRE_WORKSPACE_SUMMARY, name: 'workspace', status: 'removed' }],
  });
  await user.click(button('Check status: New Workspace'));
  expect(await screen.findByRole('button', { name: 'Try again: New Workspace' })).toBeEnabled();
});

it('keeps an open question on the Sandbox page after the dialog closes', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  transport.fetch.mockRejectedValueOnce(new TypeError('response lost'));
  const onWorkspaceCreated = vi.fn();
  const sandbox = { ...sandboxFixture(), id: WIRE_SANDBOX_DETAIL.id };
  function SandboxView() {
    const [creating, setCreating] = useState(true);
    return (
      <>
        <button onClick={() => setCreating(true)}>Open again</button>
        <SandboxWorkspaces
          sandbox={sandbox}
          contents={{ workspaces: [], agents: [], failed: false }}
          permissions={READ_ONLY}
          onRetry={vi.fn()}
          onWorkspaceCreated={onWorkspaceCreated}
          onAction={vi.fn()}
          onNavigate={vi.fn()}
        />
        {creating ? (
          <InlineWorkspaceCard
            sandboxId={sandbox.id}
            onCreated={vi.fn()}
            onClose={() => setCreating(false)}
          />
        ) : null}
      </>
    );
  }
  render(<SandboxView />, { wrapper: page(transport) });
  const dialog = () => within(screen.getByRole('dialog', { name: 'New workspace' }));
  const close = async () => {
    await user.click(dialog().getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  };
  await user.click(dialog().getByRole('button', { name: 'Workspace source' }));
  await user.click(screen.getByRole('option', { name: 'Clone a GitHub repository' }));
  const url = 'https://github.com/example/project';
  fireEvent.change(screen.getByLabelText('GitHub repository URL'), { target: { value: url } });
  fireEvent.change(screen.getByLabelText('Workspace name'), { target: { value: '' } });
  await user.click(dialog().getByRole('button', { name: 'Create workspace' }));
  await dialog().findByRole('alert');
  await close();

  const list = within(screen.getByRole('region', { name: 'Workspaces' }));
  expect(list.getByRole('alert')).toHaveTextContent('it is not clear whether the Workspace was');

  // The dialog shows what was sent, and offers no second creation.
  await user.click(screen.getByRole('button', { name: 'Open again' }));
  expect(screen.getByLabelText('GitHub repository URL')).toHaveValue(url);
  expect(screen.getByLabelText('GitHub repository URL')).toBeDisabled();
  expect(screen.getByLabelText('Workspace name')).toHaveValue('');
  expect(dialog().getByRole('button', { name: 'Create workspace' })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  await close();

  // CMA named the Workspace after its repository.
  look(transport, { name: 'project', created_at: justNow() });
  await user.click(list.getByRole('button', { name: 'Check status: New Workspace' }));
  expect(await list.findByText('The Workspace was created.')).toBeVisible();
  expect(onWorkspaceCreated).toHaveBeenCalledOnce();
  expect(writes(transport)).toEqual([
    { key: expect.any(String), body: { source: { type: 'git_repository', url } } },
  ]);
});

it('looks for the Workspace by itself after an error of the server', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  // The server repeats this answer for the same key.
  const failure = { status: 503, code: 'hierarchy_service_unavailable', detail: 'Failed' };
  transport.reply(failure, 503);
  look(transport);
  const onCreated = vi.fn();
  open(transport, onCreated);
  await user.click(button('Create workspace'));
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'CMA had a problem on its side. Try again in a moment.',
  );
  expect(screen.getByLabelText('Workspace name')).toBeEnabled();

  transport.reply(failure, 503);
  look(transport, { name: 'workspace', created_at: justNow() });
  await user.click(button('Create workspace'));
  await waitFor(() => expect(onCreated).toHaveBeenCalledOnce());
  expect(new Set(writes(transport).map(({ key }) => key)).size).toBe(2);
});

it.each([
  {
    status: 422,
    code: 'invalid_request',
    message: 'CMA did not accept this, and nothing changed. Review your choices and try again.',
  },
  {
    status: 409,
    code: 'workspace_name_conflict',
    message: 'This workspace name is already in use. Choose another workspace name.',
  },
])(
  'unlocks Workspace creation after $code so corrected inputs use a new request',
  async ({ status, code, message }) => {
    const user = userEvent.setup();
    const transport = restTransport();
    transport.reply({ status, code, detail: 'Name refused' }, status);
    const onCreated = vi.fn();
    open(transport, onCreated);
    await user.click(screen.getByRole('button', { name: 'Create workspace' }));
    const warning = await screen.findByRole('alert');
    expect(warning).toHaveTextContent(message);
    const name = screen.getByLabelText('Workspace name');
    expect(name).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Create workspace' })).toHaveFocus();
    expect(screen.getByRole('button', { name: 'Cancel' })).toHaveAttribute(
      'aria-disabled',
      'false',
    );
    if (code === 'workspace_name_conflict') {
      expect(name).toHaveAccessibleDescription(/already in use/);
      fireEvent.change(name, { target: { value: ' workspace ' } });
      expect(warning).toBeVisible();
    }
    fireEvent.change(name, { target: { value: 'corrected-workspace' } });
    if (code === 'workspace_name_conflict') {
      expect(warning).not.toBeInTheDocument();
      expect(name).not.toHaveAttribute('aria-invalid');
    } else {
      expect(warning).toBeVisible();
    }
    transport.reply(WIRE_WORKSPACE, 201);
    await user.click(screen.getByRole('button', { name: 'Create workspace' }));
    await waitFor(() => expect(onCreated).toHaveBeenCalledTimes(1));
    const sent = writes(transport);
    expect(sent).toHaveLength(2);
    expect(sent.map(({ body }) => body)).toEqual([
      { source: { type: 'empty' }, name: 'workspace' },
      { source: { type: 'empty' }, name: 'corrected-workspace' },
    ]);
    const keys = sent.map(({ key }) => key);
    expect(keys[0]).toEqual(expect.any(String));
    expect(keys[1]).toEqual(expect.any(String));
    expect(keys[0]).not.toBe(keys[1]);
  },
);

it('blocks an invalid Workspace repository and submits the corrected URL with its ref', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  const onCreated = vi.fn();
  open(transport, onCreated);
  await user.click(screen.getByRole('button', { name: 'Workspace source' }));
  const sources = screen.getByRole('listbox', { name: 'Workspace source' });
  await user.click(within(sources).getByRole('option', { name: 'Clone a GitHub repository' }));
  const repository = screen.getByLabelText('GitHub repository URL');
  const reference = screen.getByLabelText('Branch or ref (optional)');
  const create = screen.getByRole('button', { name: 'Create workspace' });
  expect(create).toHaveAttribute('aria-disabled', 'true');
  await user.type(repository, 'not-a-url');
  await user.click(reference);
  expect(repository).toHaveAttribute('aria-invalid', 'true');
  expect(repository).toHaveAccessibleDescription('Enter an HTTPS GitHub repository URL.');
  expect(create).toHaveAttribute('aria-disabled', 'true');
  await user.click(create);
  expect(transport.fetch).not.toHaveBeenCalled();

  // URL parsing normalizes an explicit default port, but the Workspace API
  // requires the literal github.com authority.
  await user.clear(repository);
  await user.type(repository, 'https://github.com:443/example/workspace');
  await user.click(reference);
  expect(repository).toHaveAttribute('aria-invalid', 'true');
  expect(create).toHaveAttribute('aria-disabled', 'true');
  await user.click(create);
  expect(transport.fetch).not.toHaveBeenCalled();

  const validUrl = 'https://github.com/example/workspace';
  await user.clear(repository);
  await user.type(repository, validUrl);
  await user.type(reference, 'feature/workspace');
  expect(repository).not.toHaveAttribute('aria-invalid');
  expect(create).toBeEnabled();
  transport.reply(WIRE_WORKSPACE, 201);
  await user.click(create);
  await waitFor(() => expect(onCreated).toHaveBeenCalledTimes(1));
  const sent = writes(transport);
  expect(sent).toHaveLength(1);
  expect(sent[0]!.body).toEqual({
    source: { type: 'git_repository', url: validUrl, reference: 'feature/workspace' },
    name: 'workspace',
  });
});

it('validates the repository basename when Workspace name is blank', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  const onCreated = vi.fn();
  open(transport, onCreated);
  await user.click(screen.getByRole('button', { name: 'Workspace source' }));
  const sources = screen.getByRole('listbox', { name: 'Workspace source' });
  await user.click(within(sources).getByRole('option', { name: 'Clone a GitHub repository' }));
  const name = screen.getByLabelText('Workspace name');
  const repository = screen.getByLabelText('GitHub repository URL');
  const create = screen.getByRole('button', { name: 'Create workspace' });
  await user.clear(name);
  fireEvent.change(repository, { target: { value: 'https://github.com/example/.hidden.git' } });
  expect(name).toHaveAccessibleDescription(/Enter a Workspace name for this repository/);
  expect(name).toHaveAttribute('aria-invalid', 'true');
  expect(create).toHaveAttribute('aria-disabled', 'true');

  const url = `https://github.com/example/${'a'.repeat(64)}.git`;
  fireEvent.change(repository, { target: { value: url } });
  expect(name).not.toHaveAttribute('aria-invalid');
  expect(create).toBeEnabled();
  transport.reply(WIRE_WORKSPACE, 201);
  await user.click(create);
  await waitFor(() => expect(onCreated).toHaveBeenCalledOnce());
  const sent = writes(transport);
  expect(sent).toHaveLength(1);
  expect(sent[0]!.body).toEqual({
    source: { type: 'git_repository', url },
  });
});
