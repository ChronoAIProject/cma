import type { Editor } from '@tiptap/core';
import { Details } from '@tiptap/extension-details';

const revealViews = new WeakMap<Node, () => void>();

export const DocumentDetails = Details.extend({
  addNodeView() {
    const createView = this.parent!();
    if (!createView) return null;
    return (props) => {
      const view = createView(props);
      let { node, decorations, innerDecorations } = props;
      // Use the extension's own visibility and button rendering without its
      // toggle command, which schedules editor focus and can hide an open node.
      revealViews.set(view.dom, () => {
        const expanded = node.type.create({ ...node.attrs, open: true }, node.content, node.marks);
        view.update?.(expanded, decorations, innerDecorations);
      });
      return {
        ...view,
        update(updatedNode, updatedDecorations, updatedInnerDecorations) {
          node = updatedNode;
          decorations = updatedDecorations;
          innerDecorations = updatedInnerDecorations;
          return view.update?.(node, decorations, innerDecorations) ?? false;
        },
      };
    };
  },
});

export function revealDetailsAncestors(editor: Editor, position: number) {
  const { state, view } = editor;
  const resolved = state.doc.resolve(position);
  const ancestors: number[] = [];
  const transaction = state.tr;
  for (let depth = 1; depth <= resolved.depth; depth++) {
    const node = resolved.node(depth);
    if (node.type.name !== 'details') continue;
    const ancestor = resolved.before(depth);
    ancestors.push(ancestor);
    if (editor.isEditable && !node.attrs.open) {
      transaction.setNodeAttribute(ancestor, 'open', true);
    }
  }
  if (transaction.docChanged) view.dispatch(transaction);
  // Preview expansion is local to the view. It must also work when the view's
  // open state differs from the saved attribute after switching editing modes.
  for (const ancestor of ancestors) {
    const dom = view.nodeDOM(ancestor);
    if (dom) revealViews.get(dom)?.();
  }
}
