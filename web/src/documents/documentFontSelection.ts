import type { Editor } from '@tiptap/react';

export function documentFontSelection(editor: Editor) {
  const { doc, selection } = editor.state;
  if (selection.empty) return String(editor.getAttributes('documentFont').family ?? 'sans');

  const families = new Set<string>();
  for (const { $from, $to } of selection.ranges) {
    doc.nodesBetween($from.pos, $to.pos, (node) => {
      if (families.size > 1) return false;
      if (node.isText) {
        const mark = node.marks.find(({ type }) => type.name === 'documentFont');
        families.add(String(mark?.attrs.family ?? 'sans'));
      }
    });
  }
  return families.size > 1 ? 'mixed' : (families.values().next().value ?? 'sans');
}
