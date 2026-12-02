import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { Tree } from '../ui/Tree';
import { useTreeFocus } from './useTreeFocus';
import { TreeRow } from './TreeRow';

const navigate = vi.fn();
const action = { id: 'open', label: 'Open details', icon: null };

function Fixture({ showChild = true }: { readonly showChild?: boolean }) {
  const focus = useTreeFocus();
  return (
    <>
      <button>Before</button>
      <div {...focus}>
        <Tree
          aria-label="Agents"
          expandedKeys={new Set(['parent'])}
          selectedKey={showChild ? 'child' : undefined}
        >
          <TreeRow
            nodeId="parent"
            level={1}
            label="Parent"
            icon={null}
            controlsId="parent-children"
            expanded
            onNavigate={navigate}
            actions={[action]}
          >
            {showChild ? (
              <TreeRow
                nodeId="child"
                parentId="parent"
                level={2}
                label="Child"
                icon={null}
                onNavigate={navigate}
                actions={[action]}
                selected
              />
            ) : null}
          </TreeRow>
        </Tree>
      </div>
      <button>After</button>
    </>
  );
}

it('tabs to the selected row, remembers arrow focus, and exits the tree in one Tab', async () => {
  const user = userEvent.setup();
  render(<Fixture />);
  const tree = within(screen.getByRole('tree'));
  const parent = tree.getByRole('treeitem', { name: /^Parent/ });
  const child = tree.getByRole('treeitem', { name: /^Child/ });
  await user.tab();
  expect(screen.getByRole('button', { name: 'Before' })).toHaveFocus();
  await user.tab();
  expect(child).toHaveFocus();
  await user.keyboard('{ArrowLeft}');
  expect(parent).toHaveFocus();
  expect(child).toHaveAttribute('tabindex', '-1');
  await user.tab();
  expect(screen.getByRole('button', { name: 'After' })).toHaveFocus();
  await user.tab({ shift: true });
  expect(parent).toHaveFocus();
  await user.keyboard('{End}');
  expect(child).toHaveFocus();
});

it('opens Options from a row and returns focus on Escape or moves out on Tab', async () => {
  const user = userEvent.setup();
  render(<Fixture />);
  const child = screen.getByRole('treeitem', { name: /^Child/ });
  await user.tab();
  await user.tab();
  expect(screen.getByRole('button', { name: 'Options for Child' })).toHaveAttribute(
    'tabindex',
    '-1',
  );
  await user.keyboard('{Shift>}{F10}{/Shift}');
  expect(await screen.findByRole('menuitem', { name: 'Open details' })).toHaveFocus();
  await user.keyboard('{Escape}');
  await waitFor(() => expect(child).toHaveFocus());
  await user.keyboard('{ContextMenu}');
  expect(await screen.findByRole('menuitem', { name: 'Open details' })).toHaveFocus();
  await user.tab();
  expect(screen.getByRole('button', { name: 'After' })).toHaveFocus();
});

it('returns focus to a visible parent if a focused child disappears', async () => {
  const user = userEvent.setup();
  const view = render(<Fixture />);
  await user.tab();
  await user.tab();
  expect(screen.getByRole('treeitem', { name: /^Child/ })).toHaveFocus();
  view.rerender(<Fixture showChild={false} />);
  await waitFor(() => expect(screen.getByRole('treeitem', { name: /^Parent/ })).toHaveFocus());
});
