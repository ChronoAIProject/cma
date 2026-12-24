import '../test/connectedAccounts';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState, type ReactElement } from 'react';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { createRestWebClient } from '../api/rest';
import { NewWorkspaceResult } from '../sandbox/NewWorkspaceResult';
import { renderWithQueryClient } from '../test/query';
import {
  restTransport,
  WIRE_SANDBOX_DETAIL,
  WIRE_WORKSPACE,
  WIRE_WORKSPACE_DETAIL,
  WIRE_WORKSPACE_SUMMARY,
} from '../test/rest';
import { InlineWorkspaceCard } from './InlineWorkspaceCard';

type Transport = ReturnType<typeof restTransport>;

function show(view: ReactElement, transport: Transport) {
  const client = createRestWebClient(transport.sdk);
  return renderWithQueryClient(view, {
    wrapper: ({ children }) => <CmaClientProvider client={client}>{children}</CmaClientProvider>,
  });
}

function open(transport: Transport, onCreated: () => void) {
  show(
    <InlineWorkspaceCard sandboxId="sandbox-1" onCreated={onCreated} onClose={vi.fn()} />,
    transport,
  );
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

const EMPTY = { type: 'empty' };

/** What the Sandbox and its Workspace say when somebody looks for the result. */
function look(
  transport: Transport,
  ...found: { name: string; created_at: string; source: object }[]
) {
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

  look(transport, { name: 'workspace', created_at: justNow(), source: EMPTY });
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
  // The connection check replaces the form for a moment, and with it the input.
  const name = () => screen.getByLabelText('Workspace name');
  fireEvent.change(name(), { target: { value: 'original-workspace' } });
  await user.click(button('Create workspace'));
  await screen.findByRole('alert');
  const isLocked = () => {
    expect(name()).toBeDisabled();
    expect(button('Workspace source')).toBeDisabled();
    expect(button('Create workspace')).toHaveAttribute('aria-disabled', 'true');
  };
  isLocked();

  // An older Workspace with this name is not the result.
  look(transport, {
    name: 'original-workspace',
    created_at: '2026-01-01T00:00:00Z',
    source: EMPTY,
  });
  await user.click(button('Check status: New Workspace'));
  await waitFor(() =>
    expect(screen.getByRole('alert')).toHaveTextContent(
      'There is no sign yet that the Workspace was created. Trying again repeats the same request, so this cannot happen twice.',
    ),
  );
  isLocked();
  expect(writes(transport)).toHaveLength(1);

  // The server could not look at the second request, so this says nothing about the first one.
  const busy = { status: 503, code: 'request_budget_unavailable', detail: 'Not counted' };
  transport.reply(busy, 503);
  await user.click(button('Try again: New Workspace'));
  await waitFor(() =>
    expect(screen.getByRole('alert')).toHaveTextContent(
      'CMA answered with an error, so it is not clear whether the Workspace was created.',
    ),
  );
  isLocked();
  expect(onCreated).not.toHaveBeenCalled();

  look(transport);
  await user.click(button('Check status: New Workspace'));
  await screen.findByRole('button', { name: 'Try again: New Workspace' });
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
  const sandboxId = WIRE_SANDBOX_DETAIL.id;
  function SandboxView() {
    const [creating, setCreating] = useState(true);
    return (
      <>
        <button onClick={() => setCreating(true)}>Open again</button>
        <section aria-label="Sandbox">
          <NewWorkspaceResult sandboxId={sandboxId} onCreated={onWorkspaceCreated} />
        </section>
        {creating ? (
          <InlineWorkspaceCard
            sandboxId={sandboxId}
            onCreated={vi.fn()}
            onClose={() => setCreating(false)}
          />
        ) : null}
      </>
    );
  }
  show(<SandboxView />, transport);
  const dialog = () => within(screen.getByRole('dialog', { name: 'New workspace' }));
  const close = async () => {
    await user.click(dialog().getByText('Close', { selector: 'button' }));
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

  const page = within(screen.getByRole('region', { name: 'Sandbox' }));
  expect(page.getByRole('alert')).toHaveTextContent('it is not clear whether the Workspace was');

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
  look(transport, {
    name: 'project',
    created_at: justNow(),
    source: { type: 'git_repository', url },
  });
  await user.click(page.getByRole('button', { name: 'Check status: New Workspace' }));
  expect(await page.findByText('The Workspace was created.')).toBeVisible();
  expect(onWorkspaceCreated).toHaveBeenCalledOnce();
  expect(writes(transport)).toEqual([
    { key: expect.any(String), body: { source: { type: 'git_repository', url } } },
  ]);
});

it('does not take a Workspace with another source for the new one', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  transport.fetch.mockRejectedValueOnce(new TypeError('response lost'));
  open(transport, vi.fn());
  await user.click(button('Create workspace'));
  await screen.findByRole('alert');
  const source = { type: 'git_repository', url: 'https://github.com/example/workspace' };
  look(transport, { name: 'workspace', created_at: justNow(), source });
  await user.click(button('Check status: New Workspace'));
  expect(
    await screen.findByRole('button', { name: 'Try again: New Workspace' }),
  ).not.toHaveAttribute('aria-disabled');
});

/** The first answer gets lost, a look finds nothing, and the server refuses the same request. */
async function refuseRepeated(
  user: ReturnType<typeof userEvent.setup>,
  transport: Transport,
  status: number,
  code: string,
) {
  transport.fetch.mockRejectedValueOnce(new TypeError('response lost'));
  await user.click(button('Create workspace'));
  await screen.findByRole('alert');
  look(transport);
  await user.click(button('Check status: New Workspace'));
  const repeat = await screen.findByRole('button', { name: 'Try again: New Workspace' });
  transport.reply({ status, code, detail: 'Refused' }, status);
  await user.click(repeat);
}

it.each([
  [402, 'owner_budget_exhausted', 'The daily model budget for this account has been used.'],
  [404, 'workspace_not_found', 'This Sandbox is no longer available.'],
])('accepts a new command after a repeated request got %s %s', async (status, code, message) => {
  const user = userEvent.setup();
  const transport = restTransport();
  const onCreated = vi.fn();
  open(transport, onCreated);
  await refuseRepeated(user, transport, status, code);
  await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent(message));

  // The server keeps its refusal for the old key, so only a new key can profit from the change.
  transport.reply(WIRE_WORKSPACE, 201);
  await user.click(button('Create workspace'));
  await waitFor(() => expect(onCreated).toHaveBeenCalledOnce());
  const [first, second, third] = writes(transport).map(({ key }) => key);
  expect(second).toBe(first);
  expect(third).not.toBe(first);
});

it('leaves it to a person if a repeated request is forbidden', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  const onCreated = vi.fn();
  open(transport, onCreated);
  // The server checks this before and after it looks for the key, so it proves nothing.
  await refuseRepeated(user, transport, 403, 'forbidden');
  await waitFor(() =>
    expect(screen.getByRole('alert')).toHaveTextContent(
      'You do not have permission to add a Workspace to this Sandbox. It is still not clear whether the Workspace was created. Look at the Workspaces of this Sandbox, under Machine, before you start again. The result can take a few minutes to appear.',
    ),
  );
  expect(button('Check status: New Workspace')).not.toHaveAttribute('aria-disabled');
  expect(button('Create workspace')).toHaveAttribute('aria-disabled', 'true');
  await user.click(button('Start again: New Workspace'));
  transport.reply(WIRE_WORKSPACE, 201);
  await user.click(button('Create workspace'));
  await waitFor(() => expect(onCreated).toHaveBeenCalledOnce());
  const [first, second, third] = writes(transport).map(({ key }) => key);
  expect(second).toBe(first);
  expect(third).not.toBe(first);
});

/** The Sandbox page, and the dialog that its menu opens. */
function DialogOnPage({ onCreated }: { readonly onCreated: () => void }) {
  const [creating, setCreating] = useState(true);
  return (
    <>
      <NewWorkspaceResult sandboxId="sandbox-1" onCreated={onCreated} />
      <button onClick={() => setCreating(true)}>Open again</button>
      {creating ? (
        <InlineWorkspaceCard
          sandboxId="sandbox-1"
          onCreated={() => setCreating(false)}
          onClose={() => setCreating(false)}
        />
      ) : null}
    </>
  );
}

it.each(['the request', 'the look'])(
  'says on the page that the Workspace was created if the dialog closes during %s',
  async (during) => {
    const user = userEvent.setup();
    const transport = restTransport();
    let answer!: (response: Response) => void;
    const slow = new Promise<Response>((resolve) => (answer = resolve));
    const onCreated = vi.fn();
    if (during === 'the look') transport.fetch.mockRejectedValueOnce(new TypeError('lost'));
    transport.fetch.mockReturnValueOnce(slow);
    show(<DialogOnPage onCreated={onCreated} />, transport);
    await user.click(button('Create workspace'));
    if (during === 'the look')
      await user.click(
        within(screen.getByRole('dialog')).getByRole('button', {
          name: 'Check status: New Workspace',
        }),
      );
    await waitFor(() =>
      expect(transport.fetch).toHaveBeenCalledTimes(during === 'the look' ? 2 : 1),
    );
    const close = within(screen.getByRole('dialog')).getByText('Close', { selector: 'button' });
    expect(close).not.toHaveAttribute('aria-disabled');
    await user.click(close);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();

    const found = { name: 'workspace', created_at: justNow(), source: EMPTY };
    if (during === 'the look') transport.reply({ ...WIRE_WORKSPACE_DETAIL, ...found });
    const listed = [{ ...WIRE_WORKSPACE_SUMMARY, name: 'workspace' }];
    const [body, status] =
      during === 'the look'
        ? [{ ...WIRE_SANDBOX_DETAIL, workspaces: listed }, 200]
        : [WIRE_WORKSPACE, 201];
    await act(async () => answer(new Response(JSON.stringify(body), { status })));
    expect(await screen.findByText('The Workspace was created.')).toBeVisible();
    // The page reads its list again.
    expect(onCreated).toHaveBeenCalledOnce();
    expect(writes(transport)).toHaveLength(1);

    await user.click(button('Dismiss: New Workspace'));
    expect(screen.queryByText('The Workspace was created.')).not.toBeInTheDocument();
  },
);

it.each(['the request', 'the look'])(
  'says it in the dialog and on the page if the dialog opens again during %s',
  async (during) => {
    const user = userEvent.setup();
    const transport = restTransport();
    let answer!: (response: Response) => void;
    const slow = new Promise<Response>((resolve) => (answer = resolve));
    if (during === 'the look') transport.fetch.mockRejectedValueOnce(new TypeError('lost'));
    transport.fetch.mockReturnValueOnce(slow);
    const onCreated = vi.fn();
    show(<DialogOnPage onCreated={onCreated} />, transport);
    await user.click(button('Create workspace'));
    await waitFor(() => expect(writes(transport)).toHaveLength(1));
    const dialog = () => within(screen.getByRole('dialog'));
    if (during === 'the look') await dialog().findByRole('alert');
    await user.click(dialog().getByText('Close', { selector: 'button' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    // The page asks, and the dialog opens in front of it.
    if (during === 'the look') await user.click(button('Check status: New Workspace'));
    await user.click(button('Open again'));
    expect(screen.getByLabelText('Workspace name')).toBeDisabled();

    const found = { name: 'workspace', created_at: justNow(), source: EMPTY };
    if (during === 'the look') transport.reply({ ...WIRE_WORKSPACE_DETAIL, ...found });
    const listed = [{ ...WIRE_WORKSPACE_SUMMARY, name: 'workspace' }];
    const [body, status] =
      during === 'the look'
        ? [{ ...WIRE_SANDBOX_DETAIL, workspaces: listed }, 200]
        : [WIRE_WORKSPACE, 201];
    await act(async () => answer(new Response(JSON.stringify(body), { status })));
    // The form can be used again, so it has to say why.
    expect(await dialog().findByText('The Workspace was created.')).toBeVisible();
    expect(screen.getAllByText('The Workspace was created.')).toHaveLength(2);
    expect(screen.getByLabelText('Workspace name')).toBeEnabled();
    expect(onCreated).toHaveBeenCalledOnce();
    expect(writes(transport)).toHaveLength(1);
  },
);

it('stays open for the next Workspace if it shows that an earlier one was created', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  let answer!: (response: Response) => void;
  transport.fetch.mockReturnValueOnce(new Promise((resolve) => (answer = resolve)));
  const onCreated = vi.fn();
  const view = (creating: boolean) =>
    creating ? (
      <InlineWorkspaceCard sandboxId="sandbox-1" onCreated={onCreated} onClose={vi.fn()} />
    ) : (
      <></>
    );
  const page = show(view(true), transport);
  await user.click(button('Create workspace'));
  await waitFor(() => expect(writes(transport)).toHaveLength(1));
  page.rerender(view(false));
  await act(async () => answer(new Response(JSON.stringify(WIRE_WORKSPACE), { status: 201 })));
  page.rerender(view(true));
  expect(screen.getByText('The Workspace was created.')).toBeVisible();
  expect(screen.getByLabelText('Workspace name')).toBeEnabled();
  expect(button('Create workspace')).not.toHaveAttribute('aria-disabled');
  expect(onCreated).not.toHaveBeenCalled();
});

it('puts the focus on the name if a repeated request finds it taken', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  open(transport, vi.fn());
  await refuseRepeated(user, transport, 409, 'workspace_name_conflict');
  const name = await screen.findByRole('textbox', { name: 'Workspace name' });
  await waitFor(() => expect(name).toBeEnabled());
  // The button that led here is gone.
  expect(name).toHaveAccessibleDescription(/already in use/);
  expect(name).toHaveFocus();
});

it('shows a refusal that no dialog was there to receive, with what was sent', async () => {
  const user = userEvent.setup();
  const transport = restTransport();
  let answer!: (response: Response) => void;
  transport.fetch.mockReturnValueOnce(new Promise((resolve) => (answer = resolve)));
  function View({ creating }: { readonly creating: boolean }) {
    return creating ? (
      <InlineWorkspaceCard sandboxId="sandbox-1" onCreated={vi.fn()} onClose={vi.fn()} />
    ) : null;
  }
  const view = show(<View creating />, transport);
  fireEvent.change(screen.getByLabelText('Workspace name'), { target: { value: 'taken-name' } });
  await user.click(button('Create workspace'));
  await waitFor(() => expect(writes(transport)).toHaveLength(1));
  view.rerender(<View creating={false} />);
  const refusal = { status: 409, code: 'workspace_name_conflict', detail: 'Name refused' };
  await act(async () => answer(new Response(JSON.stringify(refusal), { status: 409 })));
  view.rerender(<View creating />);
  expect(screen.getByLabelText('Workspace name')).toHaveValue('taken-name');
  expect(screen.getByRole('alert')).toHaveTextContent('This workspace name is already in use.');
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
  look(transport, { name: 'workspace', created_at: justNow(), source: EMPTY });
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
    expect(screen.getByRole('button', { name: 'Cancel' })).not.toHaveAttribute('aria-disabled');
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
