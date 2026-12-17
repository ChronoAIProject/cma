import { act, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { Editor, JSONContent } from '@tiptap/core';
import { MarkdownManager } from '@tiptap/markdown';
import { afterEach, expect, it, vi } from 'vitest';
import { documentExtensions } from './DocumentExtensions';
import RichDocumentEditor from './RichDocumentEditor';

afterEach(() => vi.restoreAllMocks());

function contentEditor() {
  return screen.getByRole('textbox', { name: 'Document content' }) as HTMLElement & {
    editor: Editor;
  };
}

function heading(text: string): JSONContent {
  return {
    type: 'heading',
    attrs: { level: 2 },
    content: text ? [{ type: 'text', text }] : [],
  };
}

function details(summary: string, content: JSONContent[]): JSONContent {
  return {
    type: 'details',
    attrs: { open: false },
    content: [
      { type: 'detailsSummary', content: [{ type: 'text', text: summary }] },
      { type: 'detailsContent', content },
    ],
  };
}

it.each([true, false])(
  'names mixed and date-only headings after save (editable=%s)',
  (editable) => {
    const props = { source: '', editable, onChange: vi.fn(), onSave: vi.fn() };
    const { rerender } = render(<RichDocumentEditor {...props} />);
    const date = { type: 'date', attrs: { value: '2026-12-07' } };
    act(() => {
      contentEditor().editor.commands.setContent({
        type: 'doc',
        content: [
          { ...heading(''), content: [{ type: 'text', text: 'Meeting ' }, date] },
          { ...heading(''), content: [date] },
        ],
      });
    });
    rerender(
      <RichDocumentEditor
        key="reopened"
        {...props}
        source={contentEditor().editor.getMarkdown()}
      />,
    );
    fireEvent.click(screen.getByRole('button', { name: 'On this page' }));
    const outline = screen.getByRole('navigation', { name: 'On this page' });
    for (const name of ['Meeting 2026-12-07', '2026-12-07']) {
      expect(within(contentEditor()).getByRole('heading', { name })).toBeVisible();
      expect(within(outline).getByRole('button', { name })).toHaveAttribute('title', name);
    }
  },
);

it.each([true, false])(
  'keeps a word boundary around heading line breaks (editable=%s)',
  (editable) => {
    const props = { source: '', editable, onChange: vi.fn(), onSave: vi.fn() };
    render(<RichDocumentEditor {...props} />);
    act(() => {
      contentEditor().editor.commands.setContent({
        type: 'doc',
        content: [
          {
            type: 'heading',
            attrs: { level: 2 },
            content: [
              { type: 'text', text: 'Untitled' },
              { type: 'hardBreak' },
              { type: 'text', text: 'Billing report' },
            ],
          },
        ],
      });
    });
    fireEvent.click(screen.getByRole('button', { name: 'On this page' }));
    const outline = screen.getByRole('navigation', { name: 'On this page' });
    const target = within(outline).getByRole('button', { name: 'Untitled Billing report' });
    expect(target).toHaveAttribute('title', 'Untitled Billing report');
  },
);

it.each([true, false])(
  'names empty and Unicode whitespace headings in the outline, including after reload (editable=%s)',
  (editable) => {
    expect('\u3000'.trim()).toBe('');
    const props = { source: '', editable, onChange: vi.fn(), onSave: vi.fn() };
    const { rerender } = render(<RichDocumentEditor {...props} />);
    act(() => {
      contentEditor().editor.commands.setContent({
        type: 'doc',
        content: ['QA Before', '', '\u3000', ' \t\u00a0 ', 'QA After'].map(heading),
      });
    });
    for (let reload = 0; reload < 3; reload++) {
      if (reload > 0) {
        const source = contentEditor().editor.getMarkdown();
        rerender(<RichDocumentEditor key={reload} {...props} source={source} />);
      }
      fireEvent.click(screen.getByRole('button', { name: 'On this page' }));
      const outline = screen.getByRole('navigation', { name: 'On this page' });
      const buttons = within(outline).getAllByRole('button');
      expect(buttons).toHaveLength(5);
      for (const [index, name] of [
        'QA Before',
        'Untitled heading',
        'Untitled heading',
        'Untitled heading',
        'QA After',
      ].entries()) {
        expect(buttons[index]).toHaveAccessibleName(name);
        expect(buttons[index]).toHaveAttribute('title', name);
      }
    }
  },
);

it.each([true, false])(
  'reveals every collapsed ancestor before focusing and scrolling to an outline heading (editable=%s)',
  async (editable) => {
    const user = userEvent.setup();
    const manager = new MarkdownManager({ extensions: documentExtensions() });
    const source = manager.serialize({
      type: 'doc',
      content: [
        heading('Before'),
        details('Outer', [
          details('Inner', [
            heading('Nested heading'),
            { type: 'paragraph', content: [{ type: 'text', text: 'Nested body' }] },
          ]),
        ]),
        details('Unrelated', [heading('Other heading')]),
        { type: 'paragraph', content: [{ type: 'text', text: 'After' }] },
      ],
    });
    const onChange = vi.fn();
    render(
      <RichDocumentEditor
        source={source}
        editable={editable}
        onChange={onChange}
        onSave={vi.fn()}
      />,
    );
    const content = contentEditor();
    const original = content.editor.getJSON();
    const nested = within(content).getByText('Nested heading');
    const body = within(content).getByText('Nested body');
    expect(nested).not.toBeVisible();
    expect(body).not.toBeVisible();
    const scroll = vi.fn(() => ({
      hiddenAncestor: nested.closest('[hidden]'),
      activeElement: document.activeElement,
    }));
    nested.scrollIntoView = scroll;
    await user.click(screen.getByRole('button', { name: 'On this page' }));
    const outline = screen.getByRole('navigation', { name: 'On this page' });
    const target = within(outline).getByRole('button', { name: 'Nested heading' });
    target.focus();
    await user.keyboard('{Enter}');
    expect(scroll).toHaveBeenCalledWith({ block: 'start', behavior: 'smooth' });
    expect(scroll).toHaveReturnedWith({ hiddenAncestor: null, activeElement: nested });
    expect(nested).toBeVisible();
    expect(body).toBeVisible();
    expect(nested).toHaveFocus();
    expect(within(content).getByText('Other heading')).not.toBeVisible();
    // Let any deferred editor focus run before checking the final focus owner.
    await act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
    expect(nested).toHaveFocus();

    await user.click(target);
    expect(nested).toBeVisible();
    expect(body).toBeVisible();
    expect(nested).toHaveFocus();

    fireEvent.click(
      within(content).getAllByRole('button', { name: 'Collapse details content' })[1]!,
    );
    fireEvent.click(within(content).getByRole('button', { name: 'Collapse details content' }));
    await act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
    expect(nested).not.toBeVisible();
    expect(body).not.toBeVisible();
    await user.click(target);
    expect(nested).toBeVisible();
    expect(body).toBeVisible();
    await act(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
    expect(nested).toHaveFocus();
    if (!editable) {
      expect(content.editor.getJSON()).toEqual(original);
      expect(onChange).not.toHaveBeenCalled();
    } else {
      const outer = content.editor.state.doc.child(1);
      expect(outer.attrs.open).toBe(true);
      expect(outer.child(1).child(0).attrs.open).toBe(true);
      expect(onChange).toHaveBeenLastCalledWith(content.editor.getMarkdown());
    }
  },
);

it('reveals a heading after Preview collapses a saved open section and switches back to Edit', async () => {
  const user = userEvent.setup();
  const manager = new MarkdownManager({ extensions: documentExtensions() });
  const props = {
    source: manager.serialize({
      type: 'doc',
      content: [
        details('Section', [heading('Target')]),
        { type: 'paragraph', content: [{ type: 'text', text: 'After' }] },
      ],
    }),
    onChange: vi.fn(),
    onSave: vi.fn(),
  };
  const { rerender } = render(<RichDocumentEditor {...props} editable />);
  const content = contentEditor();
  const nested = within(content).getByText('Target');
  nested.scrollIntoView = vi.fn();
  await user.click(screen.getByRole('button', { name: 'On this page' }));
  const target = within(screen.getByRole('navigation', { name: 'On this page' })).getByRole(
    'button',
    {
      name: 'Target',
    },
  );
  await user.click(target);
  const saved = content.editor.getMarkdown();
  expect(content.editor.getJSON().content?.[0]?.attrs?.open).toBe(true);
  props.onChange.mockClear();

  rerender(<RichDocumentEditor {...props} editable={false} />);
  fireEvent.click(within(content).getByRole('button', { name: 'Collapse details content' }));
  expect(nested).not.toBeVisible();
  expect(content.editor.getJSON().content?.[0]?.attrs?.open).toBe(true);
  rerender(<RichDocumentEditor {...props} editable />);
  await user.click(target);
  expect(nested).toBeVisible();
  expect(nested).toHaveFocus();
  expect(content.editor.getMarkdown()).toBe(saved);
  expect(props.onChange).not.toHaveBeenCalled();
});
