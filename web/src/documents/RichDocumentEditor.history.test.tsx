import { act, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { Editor } from '@tiptap/react';
import { expect, it, vi } from 'vitest';
import RichDocumentEditor from './RichDocumentEditor';

it('tracks editing history and retains focus after each final history action', async () => {
  const user = userEvent.setup();
  const onChange = vi.fn();
  render(<RichDocumentEditor source="Original" editable onChange={onChange} onSave={vi.fn()} />);
  const undo = screen.getByRole('button', { name: 'Undo' });
  const redo = screen.getByRole('button', { name: 'Redo' });
  const content = screen.getByRole('textbox', { name: 'Document content' }) as HTMLElement & {
    editor: Editor;
  };
  expect(undo).toHaveAttribute('aria-disabled', 'true');
  expect(redo).toHaveAttribute('aria-disabled', 'true');
  fireEvent.click(undo);
  fireEvent.click(redo);
  expect(content).toHaveTextContent('Original');
  expect(onChange).not.toHaveBeenCalled();

  act(() => {
    content.editor.commands.insertContentAt(9, ' changed');
  });
  expect(content).toHaveTextContent('Original changed');
  expect(undo).toHaveAttribute('aria-disabled', 'false');
  expect(redo).toHaveAttribute('aria-disabled', 'true');

  undo.focus();
  await user.keyboard('{Enter}');
  expect(content).toHaveTextContent(/^Original$/);
  expect(undo).toHaveAttribute('aria-disabled', 'true');
  expect(undo).toHaveFocus();
  expect(redo).toHaveAttribute('aria-disabled', 'false');

  await user.click(redo);
  expect(content).toHaveTextContent('Original changed');
  expect(redo).toHaveAttribute('aria-disabled', 'true');
  expect(redo).toHaveFocus();
});
