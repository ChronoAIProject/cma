import { act, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { Editor } from '@tiptap/react';
import { closeHistory } from '@tiptap/pm/history';
import { expect, it, vi } from 'vitest';
import RichDocumentEditor from './RichDocumentEditor';

it.each([1, 2, 3, 4, 5, 6])(
  'recognizes pasted H%i, converts it to Text, and restores its level with Undo',
  async (level) => {
    const user = userEvent.setup();
    render(<RichDocumentEditor source="" editable onChange={vi.fn()} onSave={vi.fn()} />);
    const content = screen.getByRole('textbox', { name: 'Document content' }) as HTMLElement & {
      editor: Editor;
    };
    const { editor } = content;
    act(() => {
      editor.setOptions({ editorProps: { handleScrollToSelection: () => true } });
      editor.view.pasteHTML(
        `<h3>Before</h3><h${level}>Target</h${level}><p>After</p>`,
        new Event('paste') as ClipboardEvent,
      );
      editor.commands.setTextSelection(1);
    });
    const picker = screen.getByRole('button', { name: /Paragraph style/ });
    expect(picker).toHaveTextContent('Heading 3');
    act(() => {
      const heading = within(content).getByRole('heading', { name: 'Target', level });
      editor.commands.setTextSelection(editor.view.posAtDOM(heading, 0));
      editor.view.dispatch(closeHistory(editor.state.tr));
    });
    expect(picker).toHaveTextContent(`Heading ${level}`);
    await user.click(picker);
    expect(screen.getByRole('option', { name: `Heading ${level}`, selected: true })).toBeVisible();
    expect(screen.getByRole('option', { name: 'Text' })).toHaveAttribute('aria-selected', 'false');
    await user.click(screen.getByRole('option', { name: 'Text' }));
    expect(within(content).queryByRole('heading', { name: 'Target' })).not.toBeInTheDocument();
    expect(content.querySelector('p')).toHaveTextContent('Target');
    expect(picker).toHaveTextContent('Text');

    fireEvent.click(screen.getByRole('button', { name: 'Undo' }));
    expect(within(content).getByRole('heading', { name: 'Target', level })).toBeVisible();
    expect(picker).toHaveTextContent(`Heading ${level}`);
    fireEvent.click(screen.getByRole('button', { name: 'Redo' }));
    expect(content.querySelector('p')).toHaveTextContent('Target');
    expect(picker).toHaveTextContent('Text');

    await user.click(picker);
    await user.click(screen.getByRole('option', { name: `Heading ${level}` }));
    expect(within(content).getByRole('heading', { name: 'Target', level })).toBeVisible();
    expect(editor.getMarkdown()).toContain(`${'#'.repeat(level)} Target`);
  },
);
