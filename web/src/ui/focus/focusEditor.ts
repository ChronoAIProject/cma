import type { Editor } from '@tiptap/core';

// Keep the editor's selection and restore DOM focus in the same command chain.
export function focusEditor(editor: Editor) {
  return editor.chain().focus();
}
