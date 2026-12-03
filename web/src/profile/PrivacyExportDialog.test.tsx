import { createHash } from 'node:crypto';
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { PrivacyExportDialog } from './PrivacyExportDialog';

const owner = 'subject-a';
const agent = 'agt_one';
const payload = '{"content":"recorded"}\n';
const firstWindow = { turn: null, after: null, through: null, limit: 32 };
const laterWindow = { turn: 3, after: 4, through: 6, limit: 32 };
const inventoryPath = '/api/v1/account/privacy-export';
const continuationPath = `${inventoryPath}?cursor=agt_20`;

function inventory(agents: { id: string; title: string }[], next: string | null) {
  return Response.json({ owner_subject: owner, data_class: 'retained_conversation', agents, next });
}

function secondInventoryPage() {
  return inventory([{ id: 'agt_21', title: 'Agent 21' }], null);
}

function mockInventoryRetry() {
  const firstPage = Array.from({ length: 20 }, (_, i) => ({
    id: `agt_${String(i + 1).padStart(2, '0')}`,
    title: `Agent ${i + 1}`,
  }));
  const fetchInventory = vi
    .fn<(input: string, init?: RequestInit) => Promise<Response>>()
    .mockResolvedValueOnce(inventory(firstPage, 'agt_20'))
    .mockResolvedValueOnce(new Response(null, { status: 503 }))
    .mockRejectedValue(new Error('Unexpected export request'));
  vi.stubGlobal('fetch', fetchInventory);
  return fetchInventory;
}

function transcript(window: typeof firstWindow | typeof laterWindow) {
  return Response.json({
    owner_subject: owner,
    payload,
    manifest: {
      format: 'cma.retained-conversation-page',
      version: 1,
      agent_id: agent,
      through_seq: 6,
      window,
      records: 1,
      size_bytes: new TextEncoder().encode(payload).byteLength,
      sha256: createHash('sha256').update(payload).digest('hex'),
      coverage: {
        raw_history: false,
        completeness: 'not_certified',
        retention_window: 'not_reported_by_source',
        gaps: 'known_output_gaps_are_marked',
        includes: ['recorded_user_messages'],
        excludes: ['raw_runtime_records'],
      },
      next: null,
    },
  });
}

function mockExport(fetchTranscript: (init?: RequestInit) => Promise<Response>) {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: string, init?: RequestInit) => {
      return input.endsWith('/transcript?limit=32')
        ? fetchTranscript(init)
        : inventory([{ id: agent, title: 'Example Agent' }], null);
    }),
  );
  return vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it.each([
  {
    status: 409,
    code: 'privacy_export_source_changed',
    message: 'Wait for the turn to finish, then retry',
  },
  {
    status: 503,
    code: 'privacy_export_source_unavailable',
    message: 'Try again later',
  },
])("clears the previous Agent's $code alert when selection changes", async (failure) => {
  const fetchExport = vi
    .fn<(input: string, init?: RequestInit) => Promise<Response>>()
    .mockResolvedValueOnce(
      inventory(
        [
          { id: 'agt_first', title: 'First Agent' },
          { id: 'agt_second', title: 'Second Agent' },
        ],
        null,
      ),
    )
    .mockResolvedValueOnce(
      Response.json(
        { status: failure.status, code: failure.code, detail: 'The source cannot be exported.' },
        { status: failure.status },
      ),
    )
    .mockResolvedValueOnce(
      Response.json(
        { status: 403, code: 'privacy_export_denied', detail: 'Export access was denied.' },
        { status: 403 },
      ),
    )
    .mockRejectedValue(new Error('Unexpected export request'));
  vi.stubGlobal('fetch', fetchExport);
  const actor = userEvent.setup();
  render(<PrivacyExportDialog owner={owner} onClose={vi.fn()} />);
  await screen.findByRole('option', { name: 'First Agent' });
  const select = screen.getByRole('combobox', { name: 'Agent' });
  const button = screen.getByRole('button', { name: 'Download conversation' });

  await actor.click(button);
  expect(await screen.findByRole('alert')).toHaveTextContent(failure.message);
  expect(screen.getByRole('alert')).toHaveTextContent(failure.code);
  expect(select).toHaveValue('agt_first');
  expect(fetchExport.mock.calls.map(([url]) => url)).toEqual([
    inventoryPath,
    `${inventoryPath}/agents/agt_first/transcript?limit=32`,
  ]);

  await actor.selectOptions(select, 'agt_second');
  expect(select).toHaveValue('agt_second');
  expect(screen.queryByRole('alert')).toBeNull();
  expect(button).toBeEnabled();
  expect(fetchExport).toHaveBeenCalledTimes(2);

  await actor.click(button);
  expect(await screen.findByRole('alert')).toHaveTextContent('privacy_export_denied');
  expect(fetchExport.mock.calls[2]?.[0]).toBe(
    `${inventoryPath}/agents/agt_second/transcript?limit=32`,
  );
  await actor.selectOptions(select, 'agt_first');
  expect(screen.queryByRole('alert')).toBeNull();
  expect(fetchExport).toHaveBeenCalledTimes(3);
});

it.each([
  { location: 'on the same inventory page', paginated: false },
  { location: 'across inventory pages', paginated: true },
])(
  'distinguishes same-title Agents $location by visible and accessible ID',
  async ({ paginated }) => {
    const title = 'QA Weekly Review';
    const first = { id: 'agt_07', title };
    const second = { id: 'agt_28', title };
    const firstPage = paginated
      ? Array.from({ length: 20 }, (_, i) => ({
          id: `agt_${String(i + 1).padStart(2, '0')}`,
          title: i === 6 ? title : `Agent ${i + 1}`,
        }))
      : [first, second];
    const fetchExport = vi
      .fn<(input: string, init?: RequestInit) => Promise<Response>>()
      .mockResolvedValueOnce(inventory(firstPage, paginated ? 'agt_20' : null));
    if (paginated) fetchExport.mockResolvedValueOnce(inventory([second], null));
    fetchExport.mockResolvedValueOnce(
      Response.json(
        {
          status: 503,
          code: 'privacy_export_source_unavailable',
          detail: 'The source is unavailable.',
        },
        { status: 503 },
      ),
    );
    fetchExport.mockRejectedValue(new Error('Unexpected export request'));
    vi.stubGlobal('fetch', fetchExport);
    const actor = userEvent.setup();
    render(<PrivacyExportDialog owner={owner} onClose={vi.fn()} />);
    await screen.findAllByRole('option');
    const select = screen.getByRole('combobox', { name: 'Agent' });
    await actor.selectOptions(select, first.id);

    if (paginated) {
      await actor.click(screen.getByRole('button', { name: 'More Agents' }));
      await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(21));
      expect(select).toHaveFocus();
      expect(fetchExport.mock.calls[1]?.[0]).toBe(continuationPath);
    }
    expect(select).toHaveValue(first.id);
    for (const { id } of [first, second]) {
      const option = screen.getByRole('option', { name: `${title} (${id})` });
      expect(option).toHaveTextContent(`${title} (${id})`);
      expect(option).toHaveValue(id);
    }

    await actor.selectOptions(
      select,
      screen.getByRole('option', { name: `${title} (${second.id})` }),
    );
    expect(select).toHaveValue(second.id);
    expect(fetchExport).toHaveBeenCalledTimes(paginated ? 2 : 1);
    await actor.click(screen.getByRole('button', { name: 'Download conversation' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('privacy_export_source_unavailable');
    expect(fetchExport.mock.calls.at(-1)?.[0]).toBe(
      `${inventoryPath}/agents/${second.id}/transcript?limit=32`,
    );
  },
);

it('retries the failed continuation explicitly and makes the next page selectable', async () => {
  const fetchInventory = mockInventoryRetry().mockResolvedValueOnce(secondInventoryPage());
  const clickDownload = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
  const actor = userEvent.setup();
  render(<PrivacyExportDialog owner={owner} onClose={vi.fn()} />);
  await screen.findByRole('option', { name: 'Agent 20' });
  await actor.selectOptions(screen.getByRole('combobox', { name: 'Agent' }), 'agt_20');

  await actor.click(screen.getByRole('button', { name: 'More Agents' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Select More Agents to try again.');
  expect(screen.getByRole('button', { name: 'More Agents' })).toHaveFocus();
  expect(screen.getAllByRole('option')).toHaveLength(20);
  expect(screen.getByRole('combobox', { name: 'Agent' })).toHaveValue('agt_20');
  expect(fetchInventory).toHaveBeenCalledTimes(2);

  await actor.click(screen.getByRole('button', { name: 'More Agents' }));
  await screen.findByRole('option', { name: 'Agent 21' });
  const select = screen.getByRole('combobox', { name: 'Agent' });
  expect(select).toHaveValue('agt_20');
  expect(select).toHaveFocus();
  expect(screen.getAllByRole('option')).toHaveLength(21);
  expect(screen.getByRole('button', { name: 'Download conversation' })).toBeEnabled();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(fetchInventory.mock.calls.map(([url, init]) => [url, init?.method])).toEqual([
    [inventoryPath, 'GET'],
    [continuationPath, 'GET'],
    [continuationPath, 'GET'],
  ]);
  await actor.click(screen.getByRole('button', { name: 'Download conversation' }));
  expect(fetchInventory.mock.calls[3]?.[0]).toBe(
    `${inventoryPath}/agents/agt_20/transcript?limit=32`,
  );
  await screen.findByRole('alert');
  await actor.selectOptions(select, 'agt_21');
  expect(select).toHaveValue('agt_21');
  expect(clickDownload).not.toHaveBeenCalled();
});

it('aborts a continuation retry when the dialog closes and ignores its late response', async () => {
  let resolveResponse!: (response: Response) => void;
  const response = new Promise<Response>((resolve) => {
    resolveResponse = resolve;
  });
  const fetchInventory = mockInventoryRetry().mockReturnValueOnce(response);
  const clickDownload = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
  const actor = userEvent.setup();
  const view = render(<PrivacyExportDialog owner={owner} onClose={() => view.unmount()} />);
  await screen.findByRole('option', { name: 'Agent 20' });
  await actor.click(screen.getByRole('button', { name: 'More Agents' }));
  await screen.findByRole('alert');
  await actor.click(screen.getByRole('button', { name: 'More Agents' }));
  await waitFor(() => expect(fetchInventory).toHaveBeenCalledTimes(3));
  const [url, init] = fetchInventory.mock.calls[2]!;
  expect(url).toBe(continuationPath);
  expect(init?.signal?.aborted).toBe(false);
  expect(screen.getByRole('button', { name: 'More Agents' })).toHaveFocus();
  await actor.keyboard('{Enter}');
  expect(fetchInventory).toHaveBeenCalledTimes(3);
  expect(screen.getByRole('button', { name: 'Download conversation' })).toBeDisabled();

  await actor.click(screen.getAllByRole('button', { name: /^Close$/ }).at(-1)!);
  expect(init?.signal?.aborted).toBe(true);
  await act(async () => {
    resolveResponse(secondInventoryPage());
    await response;
  });
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByRole('option', { name: 'Agent 21' })).toBeNull();
  expect(fetchInventory).toHaveBeenCalledTimes(3);
  expect(clickDownload).not.toHaveBeenCalled();
});

it('withholds the file when a valid later page arrives as the first response', async () => {
  const clickDownload = mockExport(async () => transcript(laterWindow));
  const actor = userEvent.setup();
  render(<PrivacyExportDialog owner={owner} onClose={vi.fn()} />);
  await screen.findByRole('option', { name: 'Example Agent' });
  await actor.click(screen.getByRole('button', { name: 'Download conversation' }));
  expect(await screen.findByRole('alert')).toHaveTextContent(/could not be verified/);
  expect(clickDownload).not.toHaveBeenCalled();
});

it('surfaces the server refusal code and lets the owner retry the same Agent', async () => {
  const clickDownload = mockExport(async () =>
    Response.json(
      {
        status: 503,
        code: 'privacy_export_source_unavailable',
        detail: 'The source is unavailable.',
      },
      { status: 503 },
    ),
  );
  const actor = userEvent.setup();
  render(<PrivacyExportDialog owner={owner} onClose={vi.fn()} />);
  await screen.findByRole('option', { name: 'Example Agent' });
  const button = screen.getByRole('button', { name: 'Download conversation' });
  await actor.click(button);
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'Try again later (HTTP 503, privacy_export_source_unavailable).',
  );
  expect(button).toBeEnabled();
  expect(screen.getByRole('combobox', { name: 'Agent' })).toHaveValue(agent);
  expect(clickDownload).not.toHaveBeenCalled();
});

it('cancels an in-flight page and withholds the file after the dialog closes', async () => {
  let resolveResponse!: (response: Response) => void;
  let signal: AbortSignal | null | undefined;
  const response = new Promise<Response>((resolve) => {
    resolveResponse = resolve;
  });
  const fetchTranscript = vi.fn((init?: RequestInit) => {
    signal = init?.signal;
    return response;
  });
  const clickDownload = mockExport(fetchTranscript);
  const actor = userEvent.setup();
  const view = render(<PrivacyExportDialog owner={owner} onClose={() => view.unmount()} />);
  await screen.findByRole('option', { name: 'Example Agent' });
  await actor.click(screen.getByRole('button', { name: 'Download conversation' }));
  await waitFor(() => expect(fetchTranscript).toHaveBeenCalledOnce());
  await actor.click(screen.getAllByRole('button', { name: /^Close$/ }).at(-1)!);
  expect(signal?.aborted).toBe(true);
  await act(async () => {
    resolveResponse(transcript(firstWindow));
    await response;
  });
  expect(clickDownload).not.toHaveBeenCalled();
});
