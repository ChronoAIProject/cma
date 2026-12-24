import { ApiError, TransportError, type AgentShareLink } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, render, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { unavailableClient, type CmaWebClient } from '../../api/client';
import { CmaReadScope } from '../../api/context';
import type { DocumentView } from '../../api/documents';
import type { AgentDetail } from '../../api/types';
import { createQueryClient } from '../queryClient';
import { defineCommand } from './spec';
import { useCommand, type Command } from './useCommand';

/*
 * Three commands that the pages will need later, written against the real client. No page uses
 * these definitions. They show that one shape holds a command without a value, a value that
 * exists only once, and a change of a version that somebody else can change, too.
 */

/**
 * It has no value. The server accepts it before the Agent is gone, and the owner can still read a
 * deleted Agent. So its status confirms the command. A 404 does not: the Agent may still exist, and
 * the server gives this answer to everybody who has lost the access to it.
 */
const deleteAgent = defineCommand<undefined, void>({
  name: 'test.delete-agent',
  subject: 'Delete Agent',
  outcome: 'the deletion of the Agent was started',
  shownIn: 'the Agents of this Workspace',
  keyLasts: '24 hours',
  send: (client, agentId, _input, { key, signal }) =>
    client.deleteAgent(agentId, { idempotencyKey: key, signal }),
  settle: {
    by: 'lookup',
    find: async (client, agentId, _input, { signal }) => {
      const { status } = await client.readAgent(agentId, { signal });
      return status === 'deleting' || status === 'deleted' ? { value: undefined } : undefined;
    },
  },
  codes: { final: [] },
  refusals: {},
});

interface NewLink {
  readonly secret: string;
}
interface CreatedLink {
  readonly link: AgentShareLink;
  readonly secret: string;
}
/** The browser makes the secret, and the server stores only a proof of it. */
const createShareLink = defineCommand({
  name: 'test.share-link',
  subject: 'Share link',
  outcome: 'the share link was created',
  shownIn: 'the links of this Agent',
  keyLasts: 'forever',
  onlyCopy: true,
  send: async (client, agentId, { secret }: NewLink, { key, signal }): Promise<CreatedLink> => {
    const access = client.resourceViews?.resourceAccess;
    if (!access) throw new Error('This client cannot share an Agent.');
    const body = { audience: { kind: 'public' }, mode: 'view', token: secret } as const;
    const link = await access.createAgentShareLink(agentId, body, { idempotencyKey: key, signal });
    return { link, secret };
  },
  settle: { by: 'repeat' },
  codes: { final: [], early: ['invalid_share_command'] },
  refusals: {},
});

interface Draft {
  readonly markdown: string;
  /** The version that the person changed. */
  readonly revision: number;
}
const saveDocument = defineCommand({
  name: 'test.save-document',
  subject: 'Save document',
  outcome: 'the document was saved',
  shownIn: 'the versions of this document',
  keyLasts: 'forever',
  send: async (client, documentId, { markdown, revision }: Draft, { key, signal }) => {
    const input = { markdown, expected_revision: revision };
    return documents(client).update(documentId, input, { idempotencyKey: key, signal });
  },
  settle: {
    by: 'lookup',
    find: async (client, documentId, { markdown, revision }, { signal }) => {
      const document = await documents(client).read(documentId, { signal });
      if (document.source_revision <= revision) return undefined;
      const source = await documents(client).source(documentId, {
        signal,
        revision: revision + 1,
      });
      return source.markdown === markdown ? { value: document } : undefined;
    },
  },
  codes: { final: ['document_revision_conflict'] },
  refusals: { document_revision_conflict: 'Somebody else has changed this document.' },
});
function documents({ documents }: CmaWebClient) {
  if (!documents) throw new Error('This client has no documents.');
  return documents;
}

const lost = () => new TransportError('No answer');
function page(given: Partial<CmaWebClient>) {
  const cache = createQueryClient();
  const client = { ...unavailableClient, ...given } as CmaWebClient;
  return function Page({ children }: { readonly children: ReactNode }) {
    return (
      <QueryClientProvider client={cache}>
        <CmaReadScope client={client}>{children}</CmaReadScope>
      </QueryClientProvider>
    );
  };
}
type Shown<Input, T> = { readonly current: Command<Input, T> };
const run = <Input, T>(shown: Shown<Input, T>, input: Input) =>
  act(async () => shown.current.run?.(input));
const press = <Input, T>({ current }: Shown<Input, T>, name: 'check' | 'repeat') =>
  act(async () => {
    const action = current.state === 'uncertain' ? current[name] : undefined;
    if (!action) throw new Error(`There is no ${name}.`);
    await action();
  });

async function deletedWithoutAnswer(answer: () => Promise<Pick<AgentDetail, 'status'>>) {
  const send = vi.fn<CmaWebClient['deleteAgent']>().mockRejectedValueOnce(lost());
  const readAgent = vi.fn(answer) as unknown as CmaWebClient['readAgent'];
  const onDone = vi.fn();
  const { result } = renderHook(() => useCommand(deleteAgent, 'agent-1', { onDone }), {
    wrapper: page({ deleteAgent: send, readAgent }),
  });
  await run(result, undefined);
  await press(result, 'check');
  expect(send).toHaveBeenCalledOnce();
  return { command: result.current, onDone };
}

it.each(['deleting', 'deleted'] as const)(
  'confirms a deletion by the status %s',
  async (status) => {
    const { command, onDone } = await deletedWithoutAnswer(async () => ({ status }));
    expect(command).toMatchObject({
      state: 'done',
      message: 'The deletion of the Agent was started.',
    });
    expect(onDone).toHaveBeenCalledOnce();
  },
);

it('does not take an Agent for deleted because this account can no longer read it', async () => {
  const { command, onDone } = await deletedWithoutAnswer(async () => {
    throw new ApiError(404, 'Not found', 'agent_not_found');
  });
  expect(command).toMatchObject({
    state: 'uncertain',
    message:
      'The status cannot be read, so it is not clear whether the deletion of the Agent was started. Look at the Agents of this Workspace before you start again.',
    restart: expect.any(Function),
  });
  expect(onDone).not.toHaveBeenCalled();
});

it('hands the only copy of a secret to the next component', async () => {
  const link = { id: 'link-1' };
  const create = vi.fn().mockRejectedValueOnce(lost()).mockResolvedValue(link);
  const resourceViews = { resourceAccess: { createAgentShareLink: create } };
  const wrapper = page({ resourceViews: resourceViews as never });
  const share = (onLate: (created: CreatedLink) => void) =>
    renderHook(() => useCommand(createShareLink, 'agent-1', { onLate }), { wrapper });
  const [asked, next] = [vi.fn(), vi.fn()];
  const dialog = share(asked);
  await run(dialog.result, { secret: 'only-here' });
  const { current } = dialog.result;
  const repeated =
    current.state === 'uncertain' && current.repeat ? current.repeat : () => undefined;
  dialog.unmount();
  // A component that is gone gives no command.
  await act(async () => repeated());
  expect(create).toHaveBeenCalledOnce();

  const list = share(next);
  let answer!: (value: typeof link) => void;
  create.mockReset().mockReturnValueOnce(new Promise((resolve) => (answer = resolve)));
  await act(async () => {
    const { current: open } = list.result;
    if (open.state === 'uncertain') void open.repeat?.();
  });
  list.unmount();
  await act(async () => answer(link));
  const last = share(next);
  expect(next).toHaveBeenCalledExactlyOnceWith({ link, secret: 'only-here' });
  expect(last.result.current).toMatchObject({ message: 'The share link was created.' });
  expect(asked).not.toHaveBeenCalled();
});

it('keeps two authors of one document apart', async () => {
  const saved = { id: 'doc-1', source_revision: 4 } as DocumentView;
  const update = vi.fn();
  const read = vi.fn().mockResolvedValue(saved);
  const source = vi.fn().mockResolvedValue({ markdown: 'Mine' });
  const client = { documents: { update, read, source } as never };
  const { result } = renderHook(() => useCommand(saveDocument, 'doc-1'), {
    wrapper: page(client),
  });
  // The lost answer was a success, and the version says so.
  update.mockRejectedValueOnce(lost());
  await run(result, { markdown: 'Mine', revision: 3 });
  await press(result, 'check');
  expect(result.current).toMatchObject({ state: 'done', value: saved });

  // Somebody else was faster. The next version is theirs, so the server refuses this one.
  source.mockResolvedValue({ markdown: 'Theirs' });
  update
    .mockRejectedValueOnce(lost())
    .mockRejectedValueOnce(new ApiError(409, 'Conflict', 'document_revision_conflict'));
  await run(result, { markdown: 'Mine', revision: 3 });
  await press(result, 'check');
  await press(result, 'repeat');
  expect(result.current).toMatchObject({
    state: 'refused',
    message: 'Somebody else has changed this document.',
    run: expect.any(Function),
  });
});

function WithSecret() {
  // @ts-expect-error Without `onLate`, a secret that comes late would be lost.
  useCommand(createShareLink, 'agent-1');
  // @ts-expect-error `onDone` does not run for a late result.
  useCommand(createShareLink, 'agent-1', { onDone: () => {} });
  useCommand(createShareLink, 'agent-1', { onLate: () => {} });
  // Every other command can do without it.
  useCommand(saveDocument, 'doc-1');
  return null;
}

it('compiles only if every component says what it does with a value that exists once', () => {
  const { container } = render(<WithSecret />, { wrapper: page({}) });
  expect(container).toBeEmptyDOMElement();
});
