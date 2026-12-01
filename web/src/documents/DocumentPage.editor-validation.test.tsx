import { act, fireEvent, screen } from '@testing-library/react';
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
