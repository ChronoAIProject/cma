import TaskItem from '@tiptap/extension-task-item';
import { Plugin } from '@tiptap/pm/state';

const checkboxSelector = 'label > input[type="checkbox"]';

export const DocumentTaskItem = TaskItem.extend({
  addNodeView() {
    const createNodeView = this.parent?.();
    if (!createNodeView) return null;
    return (props) => {
      const nodeView = createNodeView(props);
      const checkbox = (nodeView.dom as HTMLElement).querySelector<HTMLInputElement>(
        checkboxSelector,
      )!;
      checkbox.disabled = !props.editor.options.editable;
      return {
        ...nodeView,
        // Mode changes affect the control without changing the document.
        ignoreMutation: (mutation) =>
          (mutation.type === 'attributes' &&
            mutation.target === checkbox &&
            mutation.attributeName === 'disabled') ||
          (nodeView.ignoreMutation?.(mutation) ?? false),
      };
    };
  },
  addProseMirrorPlugins() {
    return [
      ...(this.parent?.() ?? []),
      new Plugin({
        view(view) {
          let editable = view.editable;
          return {
            update(currentView) {
              if (currentView.editable === editable) return;
              editable = currentView.editable;
              currentView.dom
                .querySelectorAll<HTMLInputElement>(
                  `li[data-type="taskItem"] > ${checkboxSelector}`,
                )
                .forEach((checkbox) => (checkbox.disabled = !editable));
            },
          };
        },
      }),
    ];
  },
}).configure({ nested: true, HTMLAttributes: { 'data-type': 'taskItem' } });
