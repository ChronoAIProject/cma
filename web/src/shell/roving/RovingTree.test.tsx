import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { RovingTree } from './RovingTree';
import { TreeRow } from '../TreeRow';
import type { CollectionItem } from '../../ui/collection/types';

function Example({
  items,
  selectedKey,
  active,
  onActivate,
}: {
  items: readonly CollectionItem<string>[];
  selectedKey?: string;
  active?: boolean;
  onActivate: (key: string) => void;
}) {
  return (
    <>
      <button>Before</button>
      <RovingTree label="Example" items={items} selectedKey={selectedKey} active={active}>
        {items.map(({ key, disabled }) => (
          <TreeRow
            key={key}
            nodeId={key}
            label="Repeated label"
            accessibleLabel={key}
            level={1}
            icon={null}
            disabled={disabled}
            onNavigate={vi.fn()}
            onActivate={() => onActivate(key)}
            actions={[{ id: 'details', label: 'Details', icon: null }]}
          />
        ))}
        {items.length === 0 ? <p>Empty collection</p> : null}
      </RovingTree>
      <button>After</button>
    </>
  );
}

const rows = () => screen.getAllByRole('treeitem');
const entry = () => screen.getByRole('tree', { name: 'Example' });

it.each([0, 1, 18])('provides one sequential entry with %i visible rows', async (count) => {
  const user = userEvent.setup();
  render(
    <Example
      items={Array.from({ length: count }, (_, index) => ({ key: String(index) }))}
      onActivate={vi.fn()}
    />,
  );
  await user.tab();
  expect(screen.getByRole('button', { name: 'Before' })).toHaveFocus();
  await user.tab();
  expect(count === 0 ? entry() : rows()[0]).toHaveFocus();
  expect(entry().querySelectorAll('[tabindex="0"]')).toHaveLength(count === 0 ? 0 : 1);
  expect(entry().querySelectorAll('.tree-row__menu[tabindex="-1"]')).toHaveLength(count);
  await user.tab();
  expect(screen.getByRole('button', { name: 'After' })).toHaveFocus();
});

it('keeps browsing separate from route selection, restores removed rows and leaves outside focus alone', async () => {
  const user = userEvent.setup();
  const onActivate = vi.fn();
  const items = [{ key: 'first' }, { key: 'second', disabled: true }, { key: 'third' }];
  const view = render(<Example items={items} selectedKey="first" onActivate={onActivate} />);
  await user.tab();
  await user.tab();
  await user.keyboard('{ArrowDown}{Enter} ');
  expect(rows()[1]).toHaveFocus();
  expect(rows()[1]).toHaveAttribute('aria-disabled', 'true');
  await user.click(within(rows()[1]!).getByRole('button', { name: 'Repeated label' }));
  expect(onActivate).not.toHaveBeenCalled();
  view.rerender(
    <Example items={[...items].reverse()} selectedKey="third" onActivate={onActivate} />,
  );
  expect(rows()[1]).toHaveAttribute('tabindex', '0');
  expect(rows()[1]).toHaveAttribute('aria-selected', 'false');
  expect(rows()[0]).toHaveAttribute('aria-selected', 'true');
  view.rerender(<Example items={[items[0]!, items[2]!]} onActivate={onActivate} />);
  expect(screen.getByRole('treeitem', { name: 'first' })).toHaveFocus();
  await user.keyboard('{End}{Enter}');
  expect(onActivate).toHaveBeenCalledExactlyOnceWith('third');
  view.rerender(<Example items={[]} onActivate={onActivate} />);
  expect(entry()).toHaveFocus();
  view.rerender(<Example items={items} onActivate={onActivate} />);
  expect(rows()[0]).toHaveFocus();
  await user.tab();
  view.rerender(<Example items={[items[2]!]} onActivate={onActivate} />);
  expect(screen.getByRole('button', { name: 'After' })).toHaveFocus();
});

it('restores Options to the row and recovers if the open menu loses its row', async () => {
  const user = userEvent.setup();
  const onActivate = vi.fn();
  const items = [{ key: 'first' }, { key: 'next' }];
  const view = render(<Example items={items} onActivate={onActivate} />);
  await user.tab();
  await user.tab();
  await user.keyboard('{Shift>}{F10}{/Shift}');
  expect(screen.getByRole('menuitem', { name: 'Details' })).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(rows()[0]).toHaveFocus();
  fireEvent.keyDown(rows()[0]!, { key: 'ContextMenu' });
  expect(screen.getByRole('menuitem', { name: 'Details' })).toHaveFocus();
  view.rerender(<Example items={[items[1]!]} onActivate={onActivate} />);
  expect(rows()[0]).toHaveFocus();
  await user.tab();
  expect(screen.getByRole('button', { name: 'After' })).toHaveFocus();
});

it('keeps modified link activation native and retains the standalone row contract', () => {
  const onNavigate = vi.fn();
  render(
    <TreeRow
      nodeId="standalone"
      label="Standalone"
      icon={null}
      level={1}
      route={{ kind: 'agent', agentId: 'agt_fixture' }}
      onNavigate={onNavigate}
      actions={[{ id: 'details', label: 'Details', icon: null }]}
    />,
  );
  const row = screen.getByRole('treeitem');
  const link = within(row).getByRole('link', { name: 'Standalone' });
  expect(row).toHaveAttribute('tabindex', '0');
  expect(within(row).getByRole('button', { name: 'Options for Standalone' }).tabIndex).toBe(0);
  expect(fireEvent.click(link, { metaKey: true })).toBe(true);
  expect(onNavigate).not.toHaveBeenCalled();
  fireEvent.click(link);
  expect(onNavigate).toHaveBeenCalledExactlyOnceWith({ kind: 'agent', agentId: 'agt_fixture' });
});
