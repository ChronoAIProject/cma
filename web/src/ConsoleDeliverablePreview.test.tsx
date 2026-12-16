import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { createClient, type AnswerDeliverable } from '@cma/client';
import { AgentFileError, type AgentFilesClient } from './api/agentFiles';
import { CmaClientProvider } from './api/context';
import { Console } from './Console';
import { FileSaveProvider } from './data/agentFiles/save';
import { deferred } from './data/testing/deferred.test-support';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from './test/agent';
import { renderAgentRoute } from './test/renderAgentRoute';
import { WIRE_AGENT } from './test/rest';
import { ToastRegion } from './ui/ToastRegion';
import './test/connectedAccounts';

const first: AnswerDeliverable = {
  id: `delivery_${'a'.repeat(64)}`,
  reference: {
    agent_id: 'agt_1',
    resource: { kind: 'live_file', path: 'first.txt' },
    name: 'first.txt',
    media_type: 'application/octet-stream',
    size_bytes: 3,
    sha256: 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
  },
  status: 'unchecked',
};
const second: AnswerDeliverable = {
  ...first,
  id: `delivery_${'b'.repeat(64)}`,
  reference: {
    ...first.reference,
    name: 'second.md',
    resource: { kind: 'document', id: `doc_${'b'.repeat(32)}`, revision: 1 },
    media_type: 'text/markdown',
  },
};
const marker = (item: AnswerDeliverable) =>
  `<!--cma-deliverable:v1:${btoa(JSON.stringify(item.reference)).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')}-->`;

async function renderPreviewConsole(
  width: number,
  { denied = () => false, files }: { denied?: () => boolean; files?: AgentFilesClient } = {},
) {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue(
    new DOMRect(0, 0, width, 844),
  );
  const sdk = createClient({
    baseUrl: 'https://cma.test',
    fetch: async (input) => {
      const path = new URL(String(input)).pathname;
      if (!path.includes('/answers/'))
        return Response.json({
          ...WIRE_AGENT,
          id: 'agt_1',
          workspace: { ...WIRE_AGENT.workspace, id: AGENT_DETAIL.workspace.id },
          sandbox: { ...WIRE_AGENT.sandbox, id: AGENT_DETAIL.sandbox.id },
        });
      const identity = { agent_id: 'agt_1', answer_id: 'event:3', turn_sequence: 1 };
      if (path.endsWith('/download'))
        return new Response('abc', { headers: { 'content-type': 'application/octet-stream' } });
      return Response.json(
        path.endsWith('/deliverables')
          ? { ...identity, items: [first, second] }
          : {
              ...identity,
              item: denied()
                ? { ...first, status: 'denied' }
                : path.endsWith(first.id)
                  ? first
                  : second,
            },
      );
    },
  });
  vi.spyOn(sdk.resourceAccess, 'effective').mockResolvedValue({
    capabilities: ['view_details'],
    owner: { kind: 'person', is_current_person: true },
    policy_revision: 1,
    revalidate_at: new Date(Date.now() + 50_000).toISOString(),
  });
  const turn = AGENT_TRANSCRIPT.turns[0]!;
  const client = agentClient({
    files,
    resourceViews: sdk,
    deliverables: sdk.agents,
    readAgentTranscript: async () => ({
      ...AGENT_TRANSCRIPT,
      turns: [
        {
          ...turn,
          messages: turn.messages!.map((message) =>
            message.role === 'assistant'
              ? {
                  ...message,
                  content: `The repository is ready.\n${marker(first)}\n${marker(second)}`,
                }
              : message,
          ),
        },
      ],
    }),
  });
  await renderAgentRoute(() =>
    render(
      <CmaClientProvider client={client}>
        <FileSaveProvider client={files}>
          <ToastRegion />
          <Console
            user={{
              id: 'owner',
              handle: 'owner',
              visitor: false,
              capabilities: ['use_own_sandboxes'],
            }}
            route={{ kind: 'agent', agentId: 'agt_1' }}
            onNavigate={vi.fn()}
            onSignOut={vi.fn()}
          />
        </FileSaveProvider>
      </CmaClientProvider>,
    ),
  );
}

afterEach(() => vi.restoreAllMocks());

it.each([1440, 390, 320])(
  'previews two answer resources at %ipx with draft and history preserved across the mobile panel switch',
  async (width) => {
    let denied = false;
    await renderPreviewConsole(width, { denied: () => denied });
    const composer = await screen.findByRole('textbox', { name: 'Message' });
    fireEvent.change(composer, { target: { value: 'My unsent draft' } });
    const history = document.querySelector('.agent-surface__conversation')!;
    Object.defineProperties(history, {
      scrollHeight: { value: 1000 },
      clientHeight: { value: 200 },
    });
    history.scrollTop = 1000;
    fireEvent.scroll(history);
    history.scrollTop = 85;
    fireEvent.scroll(history);
    const firstCard = await screen.findByRole('button', { name: 'Preview first.txt' });
    fireEvent.click(firstCard);
    let preview = await screen.findByRole('complementary', { name: 'Deliverable preview' });
    expect(
      await within(preview).findByRole('textbox', { name: 'Contents of first.txt' }),
    ).toHaveValue('abc');
    expect(document.querySelector('.frame__center')?.hasAttribute('inert')).toBe(width < 720);
    expect(composer).toBeEnabled();
    expect(firstCard).toHaveAttribute('aria-pressed', 'true');
    if (width < 720)
      fireEvent.click(within(preview).getByRole('button', { name: 'Close preview' }));
    const secondCard = screen.getByRole('button', { name: 'Preview second.md' });
    fireEvent.click(secondCard);
    preview = screen.getByRole('complementary', { name: 'Deliverable preview' });
    expect(await within(preview).findByText('abc')).toBeVisible();
    expect(firstCard).toHaveAttribute('aria-pressed', 'false');
    history.scrollTop = 130;
    fireEvent.click(within(preview).getByRole('button', { name: 'Close preview' }));
    expect(screen.queryByRole('complementary', { name: 'Deliverable preview' })).toBeNull();
    expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
    expect(composer).toHaveValue('My unsent draft');
    expect(document.querySelector('.agent-surface__conversation')).toBe(history);
    expect(history.scrollTop).toBe(85);
    expect(secondCard).toHaveFocus();
    denied = true;
    fireEvent.click(firstCard);
    await waitFor(() => {
      expect(screen.queryByRole('complementary', { name: 'Deliverable preview' })).toBeNull();
      expect(firstCard).toHaveFocus();
    });
    expect(composer).toHaveValue('My unsent draft');
  },
);

it('shows a failed Files save while a deliverable preview is open and keeps the edit', async () => {
  const filename = 'notes.txt';
  const pending = deferred<Awaited<ReturnType<AgentFilesClient['write']>>>();
  const write = vi.fn<AgentFilesClient['write']>(() => pending.promise);
  await renderPreviewConsole(1440, {
    files: {
      list: async () => [
        { path: filename, name: filename, kind: 'file', size_bytes: 8, hidden: false },
      ],
      read: async () => ({
        path: filename,
        size_bytes: 8,
        sha256: 'a'.repeat(64),
        content_base64: btoa('Original'),
      }),
      write,
      download: vi.fn(),
      remove: vi.fn(),
    },
  });

  const openFiles = () => screen.findByRole('button', { name: 'Show Agent files' });
  fireEvent.click(await openFiles());
  fireEvent.click(await screen.findByRole('button', { name: filename }));
  const editor = () => screen.findByRole('textbox', { name: `Contents of ${filename}` });
  const draft = 'Keep this edit';
  fireEvent.change(await editor(), { target: { value: draft } });
  fireEvent.click(screen.getByRole('button', { name: /^Save$/ }));
  await waitFor(() => expect(write).toHaveBeenCalledOnce());
  expect(screen.getByRole('button', { name: 'Saving…' })).toBeDisabled();

  fireEvent.click(await screen.findByRole('button', { name: 'Preview first.txt' }));
  const preview = await screen.findByRole('complementary', { name: 'Deliverable preview' });
  expect(screen.queryByRole('tab', { name: 'Files', selected: true })).toBeNull();
  expect(screen.queryByRole('textbox', { name: `Contents of ${filename}` })).toBeNull();
  expect(write.mock.calls[0]?.[2]?.signal?.aborted).toBe(false);

  await act(async () =>
    pending.reject(new AgentFileError('The file service is temporarily unavailable.', 503)),
  );
  const main = within(screen.getByRole('main'));
  const notice = await main.findByText('Save failed. Service unavailable.');
  expect(notice).toBeVisible();
  expect(notice).toHaveAttribute('role', 'alert');
  expect(screen.queryByRole('list', { name: 'Current notifications' })).toBeNull();
  expect(preview).toBeVisible();

  fireEvent.click(main.getByRole('button', { name: 'Open draft' }));
  expect(screen.queryByRole('complementary', { name: 'Deliverable preview' })).toBeNull();
  expect(await editor()).toHaveValue(draft);
  expect(screen.getByRole('button', { name: /^Save$/ })).toBeEnabled();
  expect(write).toHaveBeenCalledOnce();
});
