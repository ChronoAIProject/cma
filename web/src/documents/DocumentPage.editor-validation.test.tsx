import { act, fireEvent, screen, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { DocumentView } from '../api/documents';
import { client, id, page, view } from './DocumentPage.testFixture';

it.each(['metaKey', 'ctrlKey'])(
  'saves the title with %s and preserves its focus',
  async (modifier) => {
    let finish!: (value: DocumentView) => void;
    const update = vi.fn(
      () =>
        new Promise<DocumentView>((resolve) => {
          finish = resolve;
        }),
    );
    page(client({ update }));
    const title = await screen.findByRole('textbox', { name: 'Document title' });
    fireEvent.change(title, { target: { value: 'Updated title' } });
    title.focus();

    expect(fireEvent.keyDown(title, { key: 's', [modifier]: true })).toBe(false);
    expect(title).toHaveFocus();
    expect(title).toHaveAttribute('readonly');
    expect(update).toHaveBeenCalledExactlyOnceWith(
      id,
      { title: 'Updated title', markdown: '# Original', expected_revision: 3 },
      expect.objectContaining({ idempotencyKey: expect.any(String) }),
    );
    expect(fireEvent.keyDown(title, { key: 's', [modifier]: true })).toBe(false);
    expect(update).toHaveBeenCalledTimes(1);
    await act(async () =>
      finish({ ...view, title: 'Updated title', revision: 4, source_revision: 4 }),
    );
    expect(title).toHaveFocus();
    expect(title).not.toHaveAttribute('readonly');
    expect(screen.getByRole('status')).toHaveTextContent('Saved');
  },
);

it('describes a blank title and keeps the body draft until the title is corrected', async () => {
  const update = vi.fn();
  page(client({ update }));
  const title = await screen.findByRole('textbox', { name: 'Document title' });
  const content = await screen.findByRole('textbox', { name: 'Document content' });
  const save = screen.getByRole('button', { name: 'Save' });
  expect(title).not.toHaveAttribute('aria-invalid');
  fireEvent.change(content, { target: { value: '# Unsaved body' } });
  for (const blank of ['   ', ' ']) {
    fireEvent.change(title, { target: { value: blank } });
    fireEvent.blur(title);
    expect(title).toHaveAttribute('aria-invalid', 'true');
    expect(title).toHaveAccessibleDescription('Enter a document title.');
    expect(screen.getByRole('alert')).toHaveTextContent('Enter a document title.');
    expect(save).toBeDisabled();
    expect(fireEvent.keyDown(title, { key: 's', metaKey: true })).toBe(false);
    expect(update).not.toHaveBeenCalled();
    fireEvent.change(title, { target: { value: 'Original' } });
    expect(title).not.toHaveAttribute('aria-invalid');
    expect(screen.queryByRole('alert')).toBeNull();
    expect(save).toBeEnabled();
    expect(content).toHaveValue('# Unsaved body');
  }
});

it('retains the full comment draft and blocks submission only above the service byte limit', async () => {
  const comment = vi.fn().mockResolvedValue({ document: { ...view, revision: 4 } });
  page(client({ comment }));
  fireEvent.click(await screen.findByRole('button', { name: 'Comments' }));
  const panel = screen.getByRole('complementary', { name: 'Document comments' });
  const field = within(panel).getByRole('textbox', { name: 'Add a comment' });
  const submit = within(panel).getByRole('button', { name: 'Comment' });
  const withinLimit = 'a'.repeat(4000) + 'END';
  expect(field).not.toHaveAttribute('maxlength');
  fireEvent.change(field, { target: { value: withinLimit } });
  expect(field).toHaveValue(withinLimit);
  expect(submit).toBeEnabled();

  const atLimit = 'é'.repeat(4096);
  const overLimit = atLimit + 'TAIL';
  field.focus();
  fireEvent.change(field, { target: { value: overLimit } });
  expect(field).toHaveValue(overLimit);
  expect(field).toHaveFocus();
  expect(field).toHaveAccessibleDescription('Shorten your comment to 8 KiB or less.');
  expect(field).toHaveAttribute('aria-invalid', 'true');
  expect(submit).toBeDisabled();
  fireEvent.submit(field.closest('form')!);
  expect(comment).not.toHaveBeenCalled();

  fireEvent.change(field, { target: { value: atLimit } });
  expect(field).not.toHaveAttribute('aria-invalid');
  expect(within(panel).queryByRole('alert')).toBeNull();
  await act(async () => fireEvent.click(submit));
  expect(comment).toHaveBeenCalledExactlyOnceWith(
    id,
    { body: atLimit, document_revision: 1 },
    expect.objectContaining({ idempotencyKey: expect.any(String) }),
  );
});
