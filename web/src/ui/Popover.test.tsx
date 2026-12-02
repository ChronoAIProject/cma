import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { expect, it } from 'vitest';
import { Menu } from './Menu';
import { Modal } from './Modal';
import { Popover } from './Popover';

function Harness({ autoFocus = true }: { readonly autoFocus?: boolean }) {
  const [open, setOpen] = useState(false);
  const [listOpen, setListOpen] = useState(false);
  return (
    <>
      <Popover
        open={open}
        autoFocus={autoFocus}
        label="Card"
        onClose={() => setOpen(false)}
        anchor={
          <button type="button" aria-expanded={open} onClick={() => setOpen((was) => !was)}>
            Open card
          </button>
        }
      >
        <button type="button">First control</button>
        <Menu
          open={listOpen}
          label="Nested"
          items={[{ id: 'one', label: 'One' }]}
          onClose={() => setListOpen(false)}
          onSelect={() => setListOpen(false)}
          anchor={
            <button type="button" onClick={() => setListOpen((was) => !was)}>
              Open list
            </button>
          }
        />
      </Popover>
      <button type="button">Elsewhere</button>
    </>
  );
}

it('draws the card on the body, focuses its first control and returns focus on Escape', async () => {
  const user = userEvent.setup();
  const { container } = render(<Harness />);
  await user.click(screen.getByRole('button', { name: 'Open card' }));
  const card = screen.getByRole('dialog', { name: 'Card' });
  expect(document.body).toContainElement(card);
  expect(container).not.toContainElement(card);
  expect(screen.getByRole('button', { name: 'First control' })).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog', { name: 'Card' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Open card' })).toHaveFocus();
});

it('treats a nested portalled list as part of the card for presses and focus', async () => {
  const user = userEvent.setup();
  render(<Harness />);
  await user.click(screen.getByRole('button', { name: 'Open card' }));
  await user.click(screen.getByRole('button', { name: 'Open list' }));
  // The list's row takes focus; it is outside the card's DOM but inside its tree.
  const row = screen.getByRole('menuitem', { name: 'One' });
  expect(row).toHaveFocus();
  await act(() => new Promise((resolve) => setTimeout(resolve, 10)));
  expect(screen.getByRole('dialog', { name: 'Card' })).toBeInTheDocument();
  await user.click(row);
  expect(screen.queryByRole('menu', { name: 'Nested' })).not.toBeInTheDocument();
  expect(screen.getByRole('dialog', { name: 'Card' })).toBeInTheDocument();
});

it('closes when focus or a press leaves the card for anywhere else', async () => {
  const user = userEvent.setup();
  render(<Harness />);
  await user.click(screen.getByRole('button', { name: 'Open card' }));
  screen.getByRole('button', { name: 'Elsewhere' }).focus();
  await act(() => new Promise((resolve) => setTimeout(resolve, 10)));
  expect(screen.queryByRole('dialog', { name: 'Card' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Open card' }));
  expect(screen.getByRole('dialog', { name: 'Card' })).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Open card' }));
  expect(screen.queryByRole('dialog', { name: 'Card' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Open card' }));
  await user.click(document.body);
  expect(screen.queryByRole('dialog', { name: 'Card' })).not.toBeInTheDocument();
});

it('leaves focus on the trigger when automatic focus is disabled', async () => {
  const user = userEvent.setup();
  render(<Harness autoFocus={false} />);
  const trigger = screen.getByRole('button', { name: 'Open card' });
  await user.click(trigger);
  expect(screen.getByRole('dialog', { name: 'Card' })).toBeVisible();
  expect(trigger).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog', { name: 'Card' })).not.toBeInTheDocument();
  expect(trigger).toHaveFocus();
});

it('dismisses each nested overlay in order before the containing modal', async () => {
  const user = userEvent.setup();
  render(
    <Modal open title="Outer dialog" onClose={() => {}}>
      <Harness />
    </Modal>,
  );
  await user.click(screen.getByRole('button', { name: 'Open card' }));
  expect(screen.getByRole('button', { name: 'First control' })).toHaveFocus();
  await user.click(screen.getByRole('button', { name: 'Open list' }));
  expect(screen.getByRole('menuitem', { name: 'One' })).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('menu', { name: 'Nested' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Open list' })).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog', { name: 'Card' })).not.toBeInTheDocument();
  expect(screen.getByRole('dialog', { name: 'Outer dialog' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Open card' })).toHaveFocus();
});

function HoverPreview() {
  const [open, setOpen] = useState(false);
  return (
    <Popover
      open={open}
      autoFocus={false}
      label="Hover preview"
      onClose={() => setOpen(false)}
      anchor={
        <button
          type="button"
          onPointerEnter={() => setOpen(true)}
          onPointerLeave={() => setOpen(false)}
        >
          Preview
        </button>
      }
    >
      <button type="button">Preview action</button>
    </Popover>
  );
}

it('leaves the document unfocused when a hover preview closes without ever taking focus', async () => {
  const user = userEvent.setup();
  render(<HoverPreview />);
  const trigger = screen.getByRole('button', { name: 'Preview' });
  await user.hover(trigger);
  expect(screen.getByRole('dialog', { name: 'Hover preview' })).toBeVisible();
  expect(document.body).toHaveFocus();
  await user.unhover(trigger);
  expect(screen.queryByRole('dialog', { name: 'Hover preview' })).not.toBeInTheDocument();
  expect(document.body).toHaveFocus();
});

it('restores focus when a preview action took focus before dismissal', async () => {
  const user = userEvent.setup();
  render(<Harness autoFocus={false} />);
  const trigger = screen.getByRole('button', { name: 'Open card' });
  await user.click(trigger);
  await user.click(screen.getByRole('button', { name: 'First control' }));
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog', { name: 'Card' })).not.toBeInTheDocument();
  expect(trigger).toHaveFocus();
});
