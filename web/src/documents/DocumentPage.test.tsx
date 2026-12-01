import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { DocumentError, type DocumentsClient, type DocumentView } from '../api/documents';
import { client, editorCallbacks, id, page, view } from './DocumentPage.testFixture';
import { documentDraft, retainDocumentDraft } from './drafts';

it.each([403, 404])('shows access guidance when a document read returns %s', async (status) => {
  const api = client({
    read: vi.fn().mockRejectedValue(new DocumentError('Synthetic service diagnostic', status)),
  });
  page(api);

  const alert = await screen.findByRole('alert');
  expect(screen.getByRole('heading', { name: 'Document unavailable' })).toBeVisible();
  expect(alert).toHaveTextContent('Check the link or ask the sender for access.');
  expect(alert).not.toHaveTextContent('Synthetic service diagnostic');
  expect(screen.getByRole('button', { name: 'Back to artifacts' })).toBeEnabled();
  expect(screen.queryByRole('button', { name: 'Comments' })).not.toBeInTheDocument();
  expect(api.source).not.toHaveBeenCalled();
  expect(api.comments).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole('button', { name: 'Reload latest' }));
  await screen.findByRole('alert');
  expect(screen.getByRole('heading', { name: 'Document unavailable' })).toBeVisible();
  expect(api.read).toHaveBeenCalledTimes(2);
});

it('opens the document and enables comments after a temporary source failure', async () => {
  const api = client({
    source: vi
      .fn()
      .mockRejectedValueOnce(new DocumentError('Synthetic service diagnostic', 503))
      .mockResolvedValueOnce({ id, revision: 1, markdown: '# Original' }),
  });
  page(api);

  const alert = await screen.findByRole('alert');
  expect(alert).toHaveTextContent('Try again in a moment.');
  expect(alert).not.toHaveTextContent('Synthetic service diagnostic');
  expect(screen.getByRole('heading', { name: 'Document unavailable' })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Comments' })).not.toBeInTheDocument();

  fireEvent.click(screen.getByRole('button', { name: 'Reload latest' }));
  expect(screen.getByRole('heading', { name: 'Opening document' })).toBeVisible();
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(await screen.findByRole('textbox', { name: 'Document content' })).toHaveValue(
    '# Original',
  );
  expect(screen.queryByRole('heading', { name: 'Document unavailable' })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Comments' }));
  expect(await screen.findByRole('complementary', { name: 'Document comments' })).toBeVisible();
  expect(api.source).toHaveBeenCalledTimes(2);
});

it('preserves the same unsaved editor and source baseline through preview without a write or reload', async () => {
  const update = vi
    .fn()
    .mockResolvedValue({ ...view, title: 'Draft', revision: 4, source_revision: 4 });
  const api = client({ update });
  page(api);
  const content = await screen.findByRole('textbox', { name: 'Document content' });
  fireEvent.change(content, { target: { value: '# Unfinished draft' } });
  const title = screen.getByRole('textbox', { name: 'Document title' });
  fireEvent.change(title, { target: { value: 'Draft' } });
  fireEvent.click(screen.getByRole('button', { name: 'Preview' }));
  expect(screen.getByRole('textbox', { name: 'Document content' })).toBe(content);
  expect(content).toBeDisabled();
  expect(content).toHaveValue('# Unfinished draft');
  expect(screen.getByRole('status')).toHaveTextContent('Unsaved changes');
  expect(screen.getByText('Switch to Edit to save')).toBeVisible();
  expect(title).toBeDisabled();
  expect(title).toHaveValue('Draft');
  expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  act(() => editorCallbacks.save());
  expect(update).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Edit' }));
  expect(content).toBeEnabled();
  expect(title).toBeEnabled();
  expect(documentDraft('owner', id)?.sourceRevision).toBe(1);
  expect(api.source).toHaveBeenCalledTimes(1);
  expect(update).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Saved'));
  expect(update).toHaveBeenCalledExactlyOnceWith(
    id,
    {
      title: 'Draft',
      markdown: '# Unfinished draft',
      expected_revision: 3,
    },
    expect.objectContaining({ idempotencyKey: expect.any(String) }),
  );
});
it('keeps a clean preview out of title focus and ignores typing and save callbacks', async () => {
  const user = userEvent.setup();
  const update = vi.fn();
  page(client({ update }));
  const content = await screen.findByRole('textbox', { name: 'Document content' });
  const title = screen.getByRole('textbox', { name: 'Document title' });
  await user.click(screen.getByRole('button', { name: 'Preview' }));
  expect(title).toBeDisabled();
  title.focus();
  expect(title).not.toHaveFocus();
  await user.type(title, 'Accidental edit');
  await user.type(content, 'Accidental edit');
  await user.click(screen.getByRole('button', { name: 'Back to artifacts' }));
  await user.tab();
  expect(screen.getByRole('button', { name: 'Edit' })).toHaveFocus();
  act(() => editorCallbacks.save());
  expect(title).toHaveValue('Original');
  expect(content).toHaveValue('# Original');
  expect(screen.getByRole('status')).toHaveTextContent('Saved');
  expect(documentDraft('owner', id)).toBeUndefined();
  expect(update).not.toHaveBeenCalled();
});
it('pins source reads to the source revision, and retains the exact save key across an uncertain retry', async () => {
  const update = vi
    .fn()
    .mockRejectedValueOnce(new TypeError('Network lost'))
    .mockResolvedValueOnce({ ...view, title: 'Edited', revision: 4, source_revision: 4 });
  const api = client({ update });
  page(api);
  await screen.findByRole('textbox', { name: 'Document content' });
  expect(api.source).toHaveBeenCalledWith(id, expect.objectContaining({ revision: 1 }));
  fireEvent.change(screen.getByRole('textbox', { name: 'Document title' }), {
    target: { value: 'Edited' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('button', { name: 'Retry same save' });
  expect(screen.getByRole('textbox', { name: 'Document content' })).toBeEnabled();
  fireEvent.click(screen.getByRole('button', { name: 'Preview' }));
  expect(screen.getByRole('button', { name: 'Retry same save' })).toBeDisabled();
  fireEvent.click(screen.getByRole('button', { name: 'Retry same save' }));
  act(() => editorCallbacks.save());
  expect(update).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole('button', { name: 'Edit' }));
  expect(screen.getByRole('textbox', { name: 'Document title' })).toBeEnabled();
  fireEvent.click(screen.getByRole('button', { name: 'Retry same save' }));
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Saved'));
  expect(update.mock.calls[1]?.[1]).toEqual(update.mock.calls[0]?.[1]);
  expect(update.mock.calls[1]?.[2].idempotencyKey).toBe(update.mock.calls[0]?.[2].idempotencyKey);
});
it('preserves the original draft baseline across navigation when a newer source exists', async () => {
  retainDocumentDraft('owner', id, { title: 'Draft', markdown: '# My work', sourceRevision: 1 });
  const api = client({
    read: vi.fn().mockResolvedValue({ ...view, revision: 5, source_revision: 5 }),
    source: vi.fn().mockResolvedValue({ id, revision: 5, markdown: '# Other work' }),
  });
  const first = page(api);
  expect(await screen.findByRole('textbox', { name: 'Document content' })).toHaveValue('# My work');
  await waitFor(() => expect(documentDraft('owner', id)?.sourceRevision).toBe(1));
  first.unmount();
  page(api);
  await screen.findByRole('textbox', { name: 'Document content' });
  expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  expect(screen.getByRole('status')).toHaveTextContent('Version changed');
  expect(documentDraft('owner', id)?.sourceRevision).toBe(1);
});
it('retains an uncertain save across navigation and reconciles it using its original key', async () => {
  const update = vi
    .fn()
    .mockRejectedValueOnce(new TypeError('Network lost'))
    .mockResolvedValueOnce({ ...view, title: 'Edited', revision: 4, source_revision: 4 });
  const api = client({ update });
  const first = page(api);
  await screen.findByRole('textbox', { name: 'Document content' });
  fireEvent.change(screen.getByRole('textbox', { name: 'Document title' }), {
    target: { value: 'Edited' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByRole('button', { name: 'Retry same save' });
  first.unmount();
  vi.mocked(api.read).mockResolvedValue({
    ...view,
    title: 'Edited',
    revision: 4,
    source_revision: 4,
  });
  page(api);
  fireEvent.click(await screen.findByRole('button', { name: 'Retry same save' }));
  await waitFor(() => expect(update).toHaveBeenCalledTimes(2));
  expect(update.mock.calls[1]?.[2].idempotencyKey).toBe(update.mock.calls[0]?.[2].idempotencyKey);
});
it('does not permit a comment receipt from a newer source to authorize an overwrite', async () => {
  const api = client({
    comment: vi.fn().mockResolvedValue({ document: { ...view, revision: 6, source_revision: 5 } }),
  });
  page(api);
  await screen.findByRole('textbox', { name: 'Document content' });
  fireEvent.change(screen.getByRole('textbox', { name: 'Document content' }), {
    target: { value: '# Local work' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Comments' }));
  fireEvent.change(screen.getByRole('textbox', { name: 'Add a comment' }), {
    target: { value: 'A note' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Comment' }));
  await screen.findByText(
    'This document changed. Your draft is retained; reload the latest version before saving.',
  );
  expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  expect(documentDraft('owner', id)?.sourceRevision).toBe(1);
  expect(screen.getByRole('textbox', { name: 'Document content' })).toHaveValue('# Local work');
});

it('keeps the composer focused through a successful keyboard post', async () => {
  const user = userEvent.setup();
  let acknowledge!: (receipt: { document: DocumentView }) => void;
  const receipt = new Promise<{ document: DocumentView }>((resolve) => {
    acknowledge = resolve;
  });
  const api = client({ comment: vi.fn(() => receipt) });
  page(api);
  await screen.findByRole('textbox', { name: 'Document content' });
  await user.click(screen.getByRole('button', { name: 'Comments' }));
  const composer = await screen.findByRole('textbox', { name: 'Add a comment' });
  await user.type(composer, 'A note');
  await user.tab();
  expect(screen.getByRole('button', { name: 'Comment' })).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(composer).toHaveFocus();
  expect(composer).toHaveAttribute('readonly');
  expect(screen.getByRole('button', { name: 'Posting…' })).toBeDisabled();
  await act(async () => acknowledge({ document: { ...view, revision: 4 } }));
  expect(composer).toHaveFocus();
  expect(screen.getByText('Comment posted.')).toHaveAttribute('aria-live', 'polite');
  expect(composer).toHaveValue('');
  expect(composer).not.toHaveAttribute('readonly');
  expect(screen.getByRole('button', { name: 'Comment' })).toBeDisabled();
});

it('retains focus and the exact comment through an uncertain post and retry', async () => {
  const user = userEvent.setup();
  const comment = vi
    .fn<DocumentsClient['comment']>()
    .mockRejectedValueOnce(new TypeError('Network lost'))
    .mockResolvedValueOnce({ document: { ...view, revision: 4 } });
  const api = client({ comment });
  page(api);
  await screen.findByRole('textbox', { name: 'Document content' });
  await user.click(screen.getByRole('button', { name: 'Comments' }));
  const composer = await screen.findByRole('textbox', { name: 'Add a comment' });
  await user.type(composer, 'Retry this note');
  await user.click(screen.getByRole('button', { name: 'Comment' }));
  const retry = await screen.findByRole('button', { name: 'Retry comment' });
  expect(composer).toHaveFocus();
  expect(
    screen.getByText('Comment could not be confirmed. Retry the same comment.'),
  ).toHaveAttribute('aria-live', 'polite');
  expect(composer).toHaveValue('Retry this note');
  expect(composer).toHaveAttribute('readonly');
  await user.tab();
  expect(retry).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(composer).toHaveFocus();
  expect(comment.mock.calls[1]?.[1]).toEqual(comment.mock.calls[0]?.[1]);
  expect(comment.mock.calls[1]?.[2].idempotencyKey).toBe(comment.mock.calls[0]?.[2].idempotencyKey);
  expect(await screen.findByText('Comment posted.')).toBeInTheDocument();
});

it('leaves a refused comment focused and editable for correction', async () => {
  const user = userEvent.setup();
  page(client({ comment: vi.fn().mockRejectedValue(new DocumentError('Revision changed', 409)) }));
  await screen.findByRole('textbox', { name: 'Document content' });
  await user.click(screen.getByRole('button', { name: 'Comments' }));
  const composer = screen.getByRole('textbox', { name: 'Add a comment' });
  await user.type(composer, 'A note to correct');
  await user.click(screen.getByRole('button', { name: 'Comment' }));
  const refusal = await screen.findByText(
    'Comment could not be posted. You can edit your comment and try again.',
  );
  expect(refusal).toHaveAttribute('aria-live', 'polite');
  expect(composer).toHaveFocus();
  expect(composer).toHaveValue('A note to correct');
  expect(composer).not.toHaveAttribute('readonly');
  expect(screen.getByRole('button', { name: 'Comment' })).toBeEnabled();
});
it('preserves content after a conflict and loads the latest only after explicit discard', async () => {
  const api = client({
    update: vi.fn().mockRejectedValue(new DocumentError('Revision conflict', 409)),
  });
  page(api);
  await screen.findByRole('textbox', { name: 'Document content' });
  fireEvent.change(screen.getByRole('textbox', { name: 'Document content' }), {
    target: { value: '# Local work' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByText('Revision conflict');
  for (const mode of ['Preview', 'Edit']) {
    fireEvent.click(screen.getByRole('button', { name: mode }));
    expect(screen.getByRole('textbox', { name: 'Document title' })).toBeDisabled();
    expect(screen.getByRole('textbox', { name: 'Document content' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
    act(() => editorCallbacks.save());
  }
  expect(api.update).toHaveBeenCalledTimes(1);
  expect(screen.getByRole('textbox', { name: 'Document content' })).toHaveValue('# Local work');
  fireEvent.click(screen.getByRole('button', { name: 'Reload latest' }));
  expect(screen.getByRole('dialog', { name: 'Load the latest document?' })).toBeVisible();
  vi.mocked(api.source).mockResolvedValue({ id, revision: 1, markdown: '# Fresh source' });
  fireEvent.click(screen.getByRole('button', { name: 'Discard draft and reload' }));
  await waitFor(() =>
    expect(screen.getByRole('textbox', { name: 'Document content' })).toHaveValue('# Fresh source'),
  );
});
it.each(['read', 'comment'] as const)(
  'keeps %s access read-only without edit or sharing actions',
  async (access) => {
    page(client({ read: vi.fn().mockResolvedValue({ ...view, access }) }));
    expect(await screen.findByRole('textbox', { name: 'Document content' })).toBeDisabled();
    expect(screen.getByRole('textbox', { name: 'Document title' })).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Save' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Share' })).not.toBeInTheDocument();
  },
);

it('keeps image source that arrives asynchronously while an earlier save is being acknowledged', async () => {
  let acknowledge: ((document: DocumentView) => void) | undefined;
  const api = client({
    update: vi.fn(
      () =>
        new Promise<DocumentView>((resolve) => {
          acknowledge = resolve;
        }),
    ),
  });
  page(api);
  const content = await screen.findByRole('textbox', { name: 'Document content' });
  fireEvent.change(content, { target: { value: '# Initial edit' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(acknowledge).toBeDefined());
  fireEvent.click(screen.getByRole('button', { name: 'Preview' }));
  // FileReader completion dispatches the editor's onChange even while typing is locked.
  const withImage = '# Initial edit\n\n![Pasted image](data:image/png;base64,aGVsbG8=)';
  fireEvent.change(content, { target: { value: withImage } });
  acknowledge!({ ...view, revision: 4, source_revision: 4 });
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Unsaved changes'));
  expect(content).toHaveValue(withImage);
  await waitFor(() => {
    expect(documentDraft('owner', id)?.markdown).toBe(withImage);
    expect(documentDraft('owner', id)?.sourceRevision).toBe(4);
  });
});

it('reconciles a save admitted in Edit after switching to Preview', async () => {
  let acknowledge!: (document: DocumentView) => void;
  const update = vi.fn(
    () =>
      new Promise<DocumentView>((resolve) => {
        acknowledge = resolve;
      }),
  );
  page(client({ update }));
  const content = await screen.findByRole('textbox', { name: 'Document content' });
  fireEvent.change(content, { target: { value: '# Saved draft' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  fireEvent.click(screen.getByRole('button', { name: 'Preview' }));
  expect(screen.getByRole('status')).toHaveTextContent('Saving…');
  act(() => editorCallbacks.save());
  await act(async () => acknowledge({ ...view, revision: 4, source_revision: 4 }));
  expect(screen.getByRole('status')).toHaveTextContent('Saved');
  expect(content).toHaveValue('# Saved draft');
  expect(content).toBeDisabled();
  expect(documentDraft('owner', id)).toBeUndefined();
  expect(update).toHaveBeenCalledTimes(1);
});
