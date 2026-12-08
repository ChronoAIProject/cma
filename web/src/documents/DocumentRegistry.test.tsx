import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { DocumentQuota } from '@cma/client';
import type { DocumentPage, DocumentsClient, DocumentView } from '../api/documents';
import { DocumentRegistry } from './DocumentRegistry';

function client(
  list = vi.fn<DocumentsClient['list']>().mockResolvedValue({ items: [], next: null }),
) {
  return {
    list,
    create: vi.fn(),
    read: vi.fn(),
    source: vi.fn(),
    update: vi.fn(),
    delete: vi.fn(),
    revisions: vi.fn(),
    shares: vi.fn(),
    shareRecipients: vi.fn(),
    grant: vi.fn(),
    revoke: vi.fn(),
    links: vi.fn(),
    createLink: vi.fn(),
    revokeLink: vi.fn(),
    comments: vi.fn(),
    comment: vi.fn(),
    removeComment: vi.fn(),
  } satisfies DocumentsClient;
}

const advance = async (milliseconds = 0) => {
  await act(() => vi.advanceTimersByTimeAsync(milliseconds));
};
const PERSONAL_EMPTY_TITLE = 'A place for your next idea';
const PERSONAL_EMPTY_DESCRIPTION = 'Create a document, or save something your Agent makes.';
const SHARED_EMPTY_TITLE = 'No documents have been shared with you yet';
const SHARED_EMPTY_DESCRIPTION =
  'When another owner shares a document with your account, it appears here.';
const SEARCH_EMPTY_TITLE = 'No matching documents';
const SEARCH_EMPTY_DESCRIPTION = 'Try a different title or search term.';

const scopes = [
  {
    scope: 'all',
    label: 'All',
    heading: 'Your library',
    emptyTitle: PERSONAL_EMPTY_TITLE,
    emptyDescription: PERSONAL_EMPTY_DESCRIPTION,
  },
  {
    scope: 'owned',
    label: 'Yours',
    heading: 'Your library',
    emptyTitle: PERSONAL_EMPTY_TITLE,
    emptyDescription: PERSONAL_EMPTY_DESCRIPTION,
  },
  {
    scope: 'shared',
    label: 'Shared with you',
    heading: 'Shared documents',
    emptyTitle: SHARED_EMPTY_TITLE,
    emptyDescription: SHARED_EMPTY_DESCRIPTION,
  },
] as const;

beforeEach(() => {
  window.history.replaceState(null, '', '/artifacts');
  vi.useFakeTimers();
});
afterEach(() => vi.useRealTimers());

const whitespace = ['', ' ', '   ', '\u3000', '\u00a0', '\t', '\r\n', ' \t\u3000\u00a0 '];
const document = (letter: string, title: string): DocumentView => ({
  id: `doc_${letter.repeat(32)}`,
  owner_subject: 'owner',
  title,
  revision: 1,
  source_revision: 1,
  sha256: 'a'.repeat(64),
  size_bytes: 10,
  created_at: '2026-11-19T00:00:00Z',
  updated_at: '2026-11-19T00:00:00Z',
  origin_agent_id: null,
  access: 'owner',
});
const change = (value: string) =>
  fireEvent.change(screen.getByRole('searchbox'), { target: { value } });
const mount = (api: DocumentsClient) =>
  render(<DocumentRegistry client={api} viewer="owner" canCreate onNavigate={vi.fn()} />);

for (const populated of [false, true]) {
  it.each(scopes)(
    `keeps normal $scope results for whitespace (populated=${String(populated)})`,
    async ({ scope, label, heading, emptyTitle, emptyDescription }) => {
      const item = document('a', 'Retained document');
      const api = client(
        vi
          .fn<DocumentsClient['list']>()
          .mockResolvedValue({ items: populated ? [item] : [], next: null }),
      );
      mount(api);
      await advance();
      if (scope !== 'all') {
        fireEvent.click(screen.getByRole('button', { name: label }));
        await advance();
      }
      const calls = api.list.mock.calls.length;
      for (const value of whitespace) {
        change(value);
        await advance(200);
        expect(screen.getByRole('searchbox')).toHaveValue(
          value.replaceAll('\r', '').replaceAll('\n', ''),
        );
        expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(heading);
        expect(screen.queryByText(SEARCH_EMPTY_TITLE)).not.toBeInTheDocument();
        if (populated) {
          expect(screen.getByRole('link', { name: /Retained document/ })).toBeVisible();
          expect(screen.queryByText(emptyTitle)).not.toBeInTheDocument();
        } else {
          expect(screen.getByText(emptyTitle)).toBeVisible();
          expect(screen.getByText(emptyDescription)).toBeVisible();
          if (scope === 'shared') {
            expect(screen.queryByText(PERSONAL_EMPTY_TITLE)).not.toBeInTheDocument();
            expect(screen.queryByText(PERSONAL_EMPTY_DESCRIPTION)).not.toBeInTheDocument();
          }
        }
        expect(api.list).toHaveBeenCalledTimes(calls);
        expect(api.list).toHaveBeenLastCalledWith(
          expect.objectContaining({ scope, q: undefined, cursor: undefined }),
        );
      }
      expect(api.create).not.toHaveBeenCalled();
      expect(api.update).not.toHaveBeenCalled();
    },
  );
}

it('debounces normalized search terms while preserving raw input and internal whitespace', async () => {
  const api = client();
  mount(api);
  await advance();
  change('  report  ');
  expect(screen.getByRole('searchbox')).toHaveValue('  report  ');
  expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Search results');
  await advance(199);
  expect(api.list).toHaveBeenCalledTimes(1);
  await advance(1);
  expect(api.list).toHaveBeenLastCalledWith(
    expect.objectContaining({ q: 'report', cursor: undefined }),
  );
  expect(screen.getByText('No matching documents')).toBeVisible();
  change('report  draft');
  await advance(200);
  expect(api.list).toHaveBeenLastCalledWith(expect.objectContaining({ q: 'report  draft' }));
});

it.each(['', 'report'])(
  'retains loaded pages and the next cursor when only surrounding whitespace changes: %j',
  async (query) => {
    const first = document('a', 'First document');
    const second = document('b', 'Second document');
    const third = document('c', 'Third document');
    const api = client(
      vi.fn<DocumentsClient['list']>().mockImplementation(async (options) => {
        if (options?.cursor === 'page-2') return { items: [second], next: 'page-3' };
        if (options?.cursor === 'page-3') return { items: [third], next: null };
        return { items: [first], next: 'page-2' };
      }),
    );
    mount(api);
    await advance();
    if (query) {
      change(query);
      await advance(200);
    }
    fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
    await advance(200);
    const calls = api.list.mock.calls.length;
    change(` \u3000${query}\u00a0 `);
    fireEvent.click(screen.getByRole('button', { name: 'All' }));
    await advance(200);
    expect(api.list).toHaveBeenCalledTimes(calls);
    expect(screen.getByRole('link', { name: /First document/ })).toBeVisible();
    expect(screen.getByRole('link', { name: /Second document/ })).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
    await advance(200);
    expect(api.list).toHaveBeenLastCalledWith(
      expect.objectContaining({ q: query || undefined, cursor: 'page-3' }),
    );
    expect(screen.getByRole('link', { name: /Third document/ })).toBeVisible();
  },
);

it.each(['blank', 'query', 'scope'])(
  'discards the search cursor before the next %s list can be loaded',
  async (transition) => {
    const api = client(
      vi
        .fn<DocumentsClient['list']>()
        .mockResolvedValue({ items: [document('a', 'Previous result')], next: 'old-cursor' }),
    );
    mount(api);
    await advance();
    change('report');
    await advance(200);
    fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
    await advance(200);
    if (transition === 'scope')
      fireEvent.click(screen.getByRole('button', { name: 'Shared with you' }));
    else change(transition === 'blank' ? ' \u3000 ' : 'draft');
    expect(screen.queryByRole('button', { name: 'Load more' })).not.toBeInTheDocument();
    expect(screen.queryByRole('link', { name: /Previous result/ })).not.toBeInTheDocument();
    await advance(transition === 'blank' ? 0 : 200);
    expect(api.list).toHaveBeenLastCalledWith(
      expect.objectContaining({
        scope: transition === 'scope' ? 'shared' : 'all',
        q: transition === 'blank' ? undefined : transition === 'scope' ? 'report' : 'draft',
        cursor: undefined,
      }),
    );
  },
);

for (const rejection of [false, true]) {
  it.each(['blank', 'query', 'scope'])(
    `ignores an obsolete %s response (rejection=${String(rejection)})`,
    async (transition) => {
      let resolve!: (page: DocumentPage<DocumentView>) => void;
      let reject!: (error: Error) => void;
      const pending = new Promise<DocumentPage<DocumentView>>((yes, no) => {
        resolve = yes;
        reject = no;
      });
      const api = client();
      mount(api);
      await advance();
      api.list.mockReturnValueOnce(pending);
      change('old');
      await advance(200);
      const oldSignal = api.list.mock.lastCall?.[0]?.signal;
      api.list.mockResolvedValueOnce({ items: [document('b', 'Current result')], next: null });
      if (transition === 'scope')
        fireEvent.click(screen.getByRole('button', { name: 'Shared with you' }));
      else change(transition === 'blank' ? '   ' : 'current');
      expect(oldSignal?.aborted).toBe(true);
      await advance(200);
      await act(async () => {
        if (rejection) reject(new Error('Obsolete request failed'));
        else resolve({ items: [document('a', 'Obsolete result')], next: 'obsolete-cursor' });
      });
      expect(screen.getByRole('link', { name: /Current result/ })).toBeVisible();
      expect(screen.queryByRole('link', { name: /Obsolete result/ })).not.toBeInTheDocument();
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Load more' })).not.toBeInTheDocument();
    },
  );
}

it('keeps an empty-query failure and Retry visible through equivalent whitespace edits', async () => {
  const api = client();
  mount(api);
  await advance();
  change('report');
  await advance(200);
  api.list.mockRejectedValueOnce(new TypeError('Failed to fetch'));
  change('   ');
  await advance();
  const alert = screen.getByRole('alert');
  expect(alert).toHaveTextContent('Couldn’t load Artifacts. Check your connection and try again.');
  expect(alert).not.toHaveTextContent('Failed to fetch');
  expect(screen.queryByText('A place for your next idea')).not.toBeInTheDocument();
  expect(screen.queryByText('No matching documents')).not.toBeInTheDocument();
  const calls = api.list.mock.calls.length;
  change('\u3000\u00a0');
  await advance(200);
  expect(api.list).toHaveBeenCalledTimes(calls);
  expect(screen.getByRole('button', { name: 'Retry' })).toBeVisible();
  api.list.mockResolvedValueOnce({ items: [document('a', 'Recovered document')], next: null });
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
  await advance();
  expect(api.list).toHaveBeenLastCalledWith(
    expect.objectContaining({ scope: 'all', q: undefined, cursor: undefined }),
  );
  expect(screen.getByRole('link', { name: /Recovered document/ })).toBeVisible();
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
});

it.each(scopes)(
  'renders scope-specific heading, empty copy, and guidance for $scope without a query',
  async ({ scope, label, heading, emptyTitle, emptyDescription }) => {
    const api = client();
    const { container } = mount(api);
    await advance();
    if (scope !== 'all') {
      fireEvent.click(screen.getByRole('button', { name: label }));
      await advance();
    }
    expect(screen.getByRole('button', { name: label })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(heading);
    const empty = container.querySelector('.documents-page__empty');
    expect(empty).not.toBeNull();
    expect(within(empty as HTMLElement).getByText(emptyTitle)).toBeVisible();
    expect(within(empty as HTMLElement).getByText(emptyDescription)).toBeVisible();
    expect(within(empty as HTMLElement).queryByRole('button')).not.toBeInTheDocument();
    expect(screen.queryByText(SEARCH_EMPTY_TITLE)).not.toBeInTheDocument();
    expect(screen.queryByText(SEARCH_EMPTY_DESCRIPTION)).not.toBeInTheDocument();
    if (scope === 'shared') {
      expect(screen.queryByText(PERSONAL_EMPTY_TITLE)).not.toBeInTheDocument();
      expect(screen.queryByText(PERSONAL_EMPTY_DESCRIPTION)).not.toBeInTheDocument();
    } else {
      expect(screen.queryByText(SHARED_EMPTY_TITLE)).not.toBeInTheDocument();
      expect(screen.queryByText(SHARED_EMPTY_DESCRIPTION)).not.toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Blank document/ })).toBeVisible();
    }
    expect(screen.getByRole('button', { name: 'New document' })).toBeVisible();
  },
);

it.each(scopes)(
  'renders query-specific empty copy for $scope with a search query and restores scope copy on clear',
  async ({ scope, label, heading, emptyTitle, emptyDescription }) => {
    const api = client();
    mount(api);
    await advance();
    if (scope !== 'all') {
      fireEvent.click(screen.getByRole('button', { name: label }));
      await advance();
    }
    change('quarterly roadmap');
    await advance(200);
    expect(api.list).toHaveBeenLastCalledWith(
      expect.objectContaining({ scope, q: 'quarterly roadmap', cursor: undefined }),
    );
    expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Search results');
    expect(screen.getByText(SEARCH_EMPTY_TITLE)).toBeVisible();
    expect(screen.getByText(SEARCH_EMPTY_DESCRIPTION)).toBeVisible();
    expect(screen.queryByText(PERSONAL_EMPTY_TITLE)).not.toBeInTheDocument();
    expect(screen.queryByText(PERSONAL_EMPTY_DESCRIPTION)).not.toBeInTheDocument();
    expect(screen.queryByText(SHARED_EMPTY_TITLE)).not.toBeInTheDocument();
    expect(screen.queryByText(SHARED_EMPTY_DESCRIPTION)).not.toBeInTheDocument();
    change('');
    await advance();
    expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(heading);
    expect(screen.getByText(emptyTitle)).toBeVisible();
    expect(screen.getByText(emptyDescription)).toBeVisible();
    expect(screen.queryByText(SEARCH_EMPTY_TITLE)).not.toBeInTheDocument();
  },
);

it('updates empty-state guidance cleanly across Yours and Shared with you scope transitions', async () => {
  const api = client();
  mount(api);
  await advance();
  fireEvent.click(screen.getByRole('button', { name: 'Shared with you' }));
  await advance();
  expect(screen.getByRole('button', { name: 'Shared with you' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Shared documents');
  expect(screen.getByText(SHARED_EMPTY_TITLE)).toBeVisible();
  expect(screen.getByText(SHARED_EMPTY_DESCRIPTION)).toBeVisible();
  expect(screen.queryByText(PERSONAL_EMPTY_TITLE)).not.toBeInTheDocument();
  expect(screen.queryByText(PERSONAL_EMPTY_DESCRIPTION)).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole('button', { name: 'Yours' }));
  await advance();
  expect(screen.getByRole('button', { name: 'Yours' })).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Your library');
  expect(screen.getByText(PERSONAL_EMPTY_TITLE)).toBeVisible();
  expect(screen.getByText(PERSONAL_EMPTY_DESCRIPTION)).toBeVisible();
  expect(screen.queryByText(SHARED_EMPTY_TITLE)).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole('button', { name: 'Shared with you' }));
  await advance();
  expect(screen.getByRole('button', { name: 'Shared with you' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Shared documents');
  expect(screen.getByText(SHARED_EMPTY_TITLE)).toBeVisible();
  expect(screen.getByText(SHARED_EMPTY_DESCRIPTION)).toBeVisible();
  expect(screen.queryByText(PERSONAL_EMPTY_TITLE)).not.toBeInTheDocument();
});

it('suppresses shared empty-state copy when loading Shared with you fails', async () => {
  const api = client();
  mount(api);
  await advance();
  api.list.mockRejectedValueOnce(new TypeError('Failed to fetch'));
  fireEvent.click(screen.getByRole('button', { name: 'Shared with you' }));
  await advance();
  expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Shared documents');
  expect(screen.getByRole('alert')).toHaveTextContent(
    'Couldn’t load Artifacts. Check your connection and try again.',
  );
  expect(screen.queryByText(SHARED_EMPTY_TITLE)).not.toBeInTheDocument();
  expect(screen.queryByText(PERSONAL_EMPTY_TITLE)).not.toBeInTheDocument();
  expect(screen.queryByText(SEARCH_EMPTY_TITLE)).not.toBeInTheDocument();
});

it('returns focus after deletion and ignores a stale pending quota read after release', async () => {
  const item = document('a', 'Retained document');
  const before: DocumentQuota = {
    state: 'ready',
    deletion_available: true,
    max_document_bytes: 100,
    document_count: { used: 1, limit: 1 },
    retained_bytes: { used: 100, limit: 100 },
    retained_objects: { used: 1, limit: 1 },
  };
  let completeStaleRead!: (value: DocumentQuota) => void;
  const quota = vi
    .fn<NonNullable<DocumentsClient['quota']>>()
    .mockResolvedValueOnce(before)
    .mockResolvedValueOnce({ ...before, reclaim_state: 'pending' })
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          completeStaleRead = resolve;
        }),
    )
    .mockResolvedValueOnce({
      ...before,
      document_count: { used: 0, limit: 1 },
      reclaim_state: 'released',
    });
  const api = {
    ...client(
      vi
        .fn<DocumentsClient['list']>()
        .mockResolvedValueOnce({ items: [item], next: null })
        .mockResolvedValue({ items: [], next: null }),
    ),
    quota,
    delete: vi
      .fn<DocumentsClient['delete']>()
      .mockResolvedValue({ id: item.id, revision: 2, deleted_at: item.updated_at }),
  };
  mount(api);
  await advance();
  const opener = screen.getByRole('button', { name: `Delete ${item.title}` });
  opener.focus();
  fireEvent.click(opener);
  const dialog = within(screen.getByRole('dialog', { name: 'Delete document?' }));
  expect(dialog.getByRole('heading', { name: 'Delete document?' })).toHaveFocus();
  const confirm = dialog.getByRole('button', {
    name: 'Delete document',
  });
  confirm.focus();
  fireEvent.click(confirm);
  await advance();
  expect(opener).not.toBeInTheDocument();
  expect(screen.getByRole('searchbox')).toHaveFocus();
  expect(
    screen.getByText('Document deleted. Quota release has yet to be confirmed.'),
  ).toBeVisible();
  expect(screen.getByText(/Document slots: 1 of 1/)).toBeVisible();

  const refresh = screen.getByRole('button', { name: 'Refresh document usage' });
  refresh.focus();
  fireEvent.click(refresh);
  await advance();
  fireEvent.click(refresh);
  await advance();
  expect(screen.getByText('Quota for the deleted document was released.')).toBeVisible();
  await act(async () => completeStaleRead({ ...before, reclaim_state: 'pending' }));
  expect(screen.getByText(/Document slots: 0 of 1/)).toBeVisible();
  expect(screen.getByText('Quota for the deleted document was released.')).toBeVisible();
  expect(refresh).toHaveFocus();
  expect(api.delete).toHaveBeenCalledTimes(1);
});
