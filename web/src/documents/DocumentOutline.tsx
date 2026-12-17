import { useEffect, useMemo } from 'react';
import type { EditorEvents } from '@tiptap/core';
import type { Transaction } from '@tiptap/pm/state';
import { useEditorState, type Editor } from '@tiptap/react';
import { focusElement } from '../ui/focus/focusElement';
import { revealDetailsAncestors } from './DocumentDetails';

function focusHeading(editor: Editor, heading: HTMLElement) {
  // Place the caret first so Chromium keeps focus on the editable heading.
  if (editor.isEditable) heading.ownerDocument.getSelection()?.collapse(heading, 0);
  focusElement(heading, { preventScroll: true });
}

function usePreserveHeadingFocus(editor: Editor | null) {
  useEffect(() => {
    if (!editor) return;
    const focusedHeadings = new WeakMap<Transaction, { element: HTMLElement; position: number }>();
    const remember = ({ transaction, nextState }: EditorEvents['beforeTransaction']) => {
      const { view } = editor;
      const element = view.root.activeElement;
      if (
        view.state.doc === nextState.doc ||
        !(element instanceof HTMLElement) ||
        !element.matches('h1, h2, h3, h4, h5, h6') ||
        !view.dom.contains(element)
      )
        return;
      focusedHeadings.set(transaction, { element, position: view.posAtDOM(element, 0) });
    };
    const restore = ({ transaction, appendedTransactions }: EditorEvents['transaction']) => {
      const focused = focusedHeadings.get(transaction);
      focusedHeadings.delete(transaction);
      // An editor update can replace the heading element. Restore focus only
      // when the redraw removed that element and focus fell back to the page.
      if (!focused || focused.element.isConnected) return;
      const { view } = editor;
      if (view.root.activeElement !== view.dom.ownerDocument.body) return;
      let position = focused.position;
      for (const change of [transaction, ...appendedTransactions]) {
        const mapped = change.mapping.mapResult(position);
        if (mapped.deleted) return;
        position = mapped.pos;
      }
      const resolved = view.state.doc.resolve(position);
      if (resolved.parent.type.name !== 'heading') return;
      const heading = view.nodeDOM(resolved.before());
      if (heading instanceof HTMLElement) focusHeading(editor, heading);
    };
    editor.on('beforeTransaction', remember);
    editor.on('transaction', restore);
    return () => {
      editor.off('beforeTransaction', remember);
      editor.off('transaction', restore);
    };
  }, [editor]);
}

/** The editor's immutable document changes on edits, not on cursor movement. */
export function DocumentOutline({
  editor,
  open,
}: {
  readonly editor: Editor | null;
  readonly open: boolean;
}) {
  usePreserveHeadingFocus(editor);
  const document = useEditorState({
    editor,
    selector: ({ editor: current }) => current?.state.doc,
  });
  const headings = useMemo(() => {
    const items: { position: number; level: number; text: string }[] = [];
    document?.descendants((node, position) => {
      if (node.type.name === 'heading')
        items.push({
          position,
          level: Number(node.attrs.level),
          text:
            node
              .textBetween(0, node.content.size, null, (leaf) =>
                leaf.type.name === 'hardBreak' ? ' ' : leaf.textContent,
              )
              .trim() || 'Untitled heading',
        });
    });
    return items;
  }, [document]);
  return (
    <nav className="document-outline" aria-label="On this page" hidden={!open}>
      <p>On this page</p>
      {headings.length ? (
        <ol>
          {headings.map((heading) => (
            <li key={heading.position} data-level={heading.level}>
              <button
                type="button"
                title={heading.text}
                onClick={() => {
                  if (!editor) return;
                  revealDetailsAncestors(editor, heading.position);
                  const node = editor.view.nodeDOM(heading.position);
                  if (!(node instanceof HTMLElement)) return;
                  focusHeading(editor, node);
                  node.scrollIntoView({
                    block: 'start',
                    behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches
                      ? 'instant'
                      : 'smooth',
                  });
                }}
              >
                {heading.text}
              </button>
            </li>
          ))}
        </ol>
      ) : (
        <span>Add headings to navigate your document.</span>
      )}
    </nav>
  );
}
