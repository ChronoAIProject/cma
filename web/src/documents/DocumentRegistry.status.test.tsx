import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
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

const document = (
  letter: string,
  title: string,
  access: DocumentView['access'] = 'owner',
): DocumentView => ({
  id: `doc_${letter.repeat(32)}`,
  owner_subject: access === 'owner' ? 'owner' : 'other',
  title,
  revision: 1,
  source_revision: 1,
  sha256: 'a'.repeat(64),
  size_bytes: 10,
  created_at: '2026-11-19T00:00:00Z',
  updated_at: '2026-11-19T00:00:00Z',
  origin_agent_id: null,
  access,
});

const mount = (api: DocumentsClient) =>
  render(<DocumentRegistry client={api} viewer="owner" canCreate onNavigate={vi.fn()} />);

const liveStatus = (container: HTMLElement) => {
  const status = container.querySelector<HTMLElement>('[role="status"][aria-live="polite"]');
  expect(status).not.toBeNull();
  return status as HTMLElement;
};

const deferred = () => {
  let resolve!: (page: DocumentPage<DocumentView>) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<DocumentPage<DocumentView>>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
};

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

it('keeps the polite live region mounted and announces zero, one, multiple, cleared, and repeated searches without moving focus', async () => {
  const docs = [
    document('a', 'Product brief'),
    document('b', 'Release checklist'),
    document('c', 'Release notes'),
  ];
  let pending = deferred();
  const list = vi.fn<DocumentsClient['list']>().mockImplementation(async (options) => {
    if (options?.q === 'product') return pending.promise;
    const matches = docs.filter((item) =>
      item.title.toLowerCase().includes((options?.q ?? '').toLowerCase()),
    );
    return { items: matches, next: null };
  });
  const { container } = mount(client(list));
  const status = liveStatus(container);
  expect(status).toHaveClass('sr-only');
  expect(status).toHaveAttribute('aria-atomic', 'true');
  expect(status).toHaveTextContent('');

  await advance();
  expect(status).toHaveTextContent('');

  const search = screen.getByRole('searchbox', { name: 'Search artifacts' });
  search.focus();
  expect(search).toHaveFocus();

  fireEvent.change(search, { target: { value: 'zz-cma-no-match-20261130' } });
  expect(status).toHaveTextContent('');
  await advance(199);
  expect(status).toHaveTextContent('');
  await advance(1);
  expect(screen.getByText('No matching documents')).toBeVisible();
  expect(status).toHaveTextContent('0 documents found');
  expect(liveStatus(container)).toBe(status);
  expect(search).toHaveFocus();

  // Updating to a new in-flight query clears the prior count until the active search settles.
  pending = deferred();
  fireEvent.change(search, { target: { value: 'product' } });
  expect(status).toHaveTextContent('');
  await advance(200);
  expect(status).toHaveTextContent('');
  expect(search).toHaveFocus();
  await act(async () => {
    pending.resolve({ items: [docs[0]!], next: null });
  });
  expect(status).toHaveTextContent('1 document found');
  expect(search).toHaveFocus();

  // Multiple settled matches update the count cleanly.
  fireEvent.change(search, { target: { value: 'release' } });
  expect(status).toHaveTextContent('');
  await advance(200);
  expect(status).toHaveTextContent('2 documents found');
  expect(search).toHaveFocus();

  // Clearing restores the normal list with an empty search status.
  fireEvent.change(search, { target: { value: '' } });
  expect(status).toHaveTextContent('');
  await advance();
  expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Your library');
  expect(screen.queryByText('No matching documents')).not.toBeInTheDocument();
  expect(status).toHaveTextContent('');
  expect(search).toHaveFocus();

  // Re-entering the same unmatched term repopulates the same live-region node.
  fireEvent.change(search, { target: { value: 'zz-cma-no-match-20261130' } });
  expect(status).toHaveTextContent('');
  await advance(200);
  expect(screen.getByText('No matching documents')).toBeVisible();
  expect(status).toHaveTextContent('0 documents found');
  expect(liveStatus(container)).toBe(status);
  expect(search).toHaveFocus();
});

it('announces paginated search counts and updates when loading more results', async () => {
  const first = document('a', 'Report 1');
  const second = document('b', 'Report 2');
  const third = document('c', 'Report 3');
  const list = vi.fn<DocumentsClient['list']>().mockImplementation(async (options) => {
    if (!options?.q) return { items: [first], next: null };
    if (options.cursor === 'page-2') return { items: [second], next: 'page-3' };
    if (options.cursor === 'page-3') return { items: [third], next: null };
    return { items: [first], next: 'page-2' };
  });
  const { container } = mount(client(list));
  const status = liveStatus(container);
  await advance();

  fireEvent.change(screen.getByRole('searchbox', { name: 'Search artifacts' }), {
    target: { value: 'report' },
  });
  await advance(200);
  expect(status).toHaveTextContent('1 document shown, more available');

  fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
  await advance(200);
  expect(status).toHaveTextContent('2 documents shown, more available');

  fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
  await advance(200);
  expect(status).toHaveTextContent('3 documents found');
});

it('ignores obsolete search responses and updates status on scope transitions', async () => {
  const stale = deferred();
  const sharedDoc = document('b', 'Shared report', 'read');
  const list = vi.fn<DocumentsClient['list']>().mockResolvedValue({ items: [], next: null });
  const { container } = mount(client(list));
  const status = liveStatus(container);
  await advance();

  list.mockReturnValueOnce(stale.promise);
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search artifacts' }), {
    target: { value: 'stale' },
  });
  await advance(200);
  expect(status).toHaveTextContent('');

  list.mockResolvedValueOnce({ items: [], next: null });
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search artifacts' }), {
    target: { value: 'missing' },
  });
  await advance(200);
  expect(status).toHaveTextContent('0 documents found');

  await act(async () => {
    stale.resolve({ items: [document('a', 'Stale report'), sharedDoc], next: null });
  });
  expect(status).toHaveTextContent('0 documents found');

  list.mockResolvedValueOnce({ items: [sharedDoc], next: null });
  fireEvent.click(screen.getByRole('button', { name: 'Shared with you' }));
  expect(status).toHaveTextContent('');
  await advance(200);
  expect(status).toHaveTextContent('1 document found');
});

it('announces only a successful empty shared result when there is no search query', async () => {
  const list = vi.fn<DocumentsClient['list']>().mockResolvedValue({ items: [], next: null });
  const { container } = mount(client(list));
  const status = liveStatus(container);
  const shared = screen.getByRole('button', { name: 'Shared with you' });
  await advance();

  list.mockRejectedValueOnce(new TypeError('Failed to fetch'));
  fireEvent.click(shared);
  await advance();
  expect(screen.getByRole('alert')).toBeVisible();
  expect(status).toBeEmptyDOMElement();

  const pending = deferred();
  list.mockReturnValueOnce(pending.promise);
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
  await advance();
  expect(status).toBeEmptyDOMElement();
  await act(async () => pending.resolve({ items: [], next: null }));
  expect(status).toHaveTextContent('No shared documents found.');

  fireEvent.click(screen.getByRole('button', { name: 'All' }));
  await advance();
  expect(status).toBeEmptyDOMElement();

  list.mockResolvedValueOnce({ items: [document('b', 'Shared report', 'read')], next: null });
  fireEvent.click(shared);
  await advance();
  expect(screen.getByRole('link', { name: /Shared report/ })).toBeVisible();
  expect(status).toBeEmptyDOMElement();
});

it('keeps the search live region empty on error and announces results after Retry recovers', async () => {
  const list = vi.fn<DocumentsClient['list']>().mockResolvedValue({ items: [], next: null });
  const { container } = mount(client(list));
  const status = liveStatus(container);
  await advance();

  list.mockRejectedValueOnce(new TypeError('Failed to fetch'));
  fireEvent.change(screen.getByRole('searchbox', { name: 'Search artifacts' }), {
    target: { value: 'missing' },
  });
  await advance(200);
  expect(screen.getByRole('alert')).toHaveTextContent(
    'Couldn’t load Artifacts. Check your connection and try again.',
  );
  expect(status).toHaveTextContent('');

  const pending = deferred();
  list.mockReturnValueOnce(pending.promise);
  const retry = screen.getByRole('button', { name: 'Retry' });
  retry.focus();
  fireEvent.click(retry);
  const search = screen.getByRole('searchbox', { name: 'Search artifacts' });
  expect(search).toHaveFocus();
  expect(search).toHaveValue('missing');
  expect(screen.getByRole('status', { name: 'Loading artifacts' })).toBeVisible();
  await advance(200);
  const scope = screen.getByRole('button', { name: 'All' });
  scope.focus();
  await act(async () =>
    pending.resolve({ items: [document('a', 'Recovered report')], next: null }),
  );
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(status).toHaveTextContent('1 document found');
  expect(scope).toHaveFocus();
});
