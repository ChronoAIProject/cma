import { readFileSync, readdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { useLayoutEffect, useRef, useState } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { Modal } from './Modal';
import { useEscapeDismiss, usePlateFocus } from './plate';

function open(onClose = vi.fn()) {
  render(
    <div>
      <button type="button">behind</button>
      <Modal
        open
        title="Environment profiles"
        onClose={onClose}
        footer={<button type="button">Save</button>}
      >
        <button type="button">inside</button>
      </Modal>
    </div>,
  );
  return onClose;
}

describe('the dialog', () => {
  it('announces itself as a modal labelled by its heading', () => {
    open();
    const dialog = screen.getByRole('dialog', { name: 'Environment profiles' });
    expect(dialog).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'behind' })).toBeNull();
  });

  it('moves focus inside on open', () => {
    open();
    // Otherwise a keyboard user is left on the page behind, with no signal
    // anything happened.
    expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus();
  });

  it.each([false, true])(
    'uses the preferred safe action only when enabled (disabled=%s)',
    (disabled) => {
      render(
        <Modal
          open
          title="Keep your draft?"
          onClose={vi.fn()}
          footer={
            <button data-initial-focus="true" disabled={disabled}>
              Keep editing
            </button>
          }
        />,
      );
      expect(
        screen.getByRole('button', { name: disabled ? 'Close' : 'Keep editing' }),
      ).toHaveFocus();
    },
  );

  it('closes on Escape', async () => {
    const user = userEvent.setup();
    const onClose = open();

    await user.keyboard('{Escape}');

    expect(onClose).toHaveBeenCalledOnce();
  });

  it('holds an unresolved command dialog until its caller makes it dismissible', async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<Modal open dismissible={false} title="Unresolved command" onClose={onClose} />);

    expect(screen.getByRole('button', { name: 'Close' })).toBeDisabled();
    await user.keyboard('{Escape}');
    await user.click(document.querySelector('.react-aria-ModalOverlay') as HTMLElement);

    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole('dialog', { name: 'Unresolved command' })).toBeInTheDocument();
  });

  it('closes on the close control', async () => {
    const user = userEvent.setup();
    const onClose = open();

    await user.click(screen.getByRole('button', { name: 'Close' }));

    expect(onClose).toHaveBeenCalledOnce();
  });

  it('closes on a scrim click but not on a click inside', async () => {
    const user = userEvent.setup();
    const onClose = open();

    await user.click(screen.getByRole('button', { name: 'inside' }));
    expect(onClose).not.toHaveBeenCalled();

    // The mask is the only part of the overlay that dismisses.
    await user.click(document.querySelector('.react-aria-ModalOverlay') as HTMLElement);
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('traps Tab so the page behind stays unreachable', async () => {
    const user = userEvent.setup();
    open();

    // Forward off the last control wraps to the first, rather than landing on
    // the button behind the scrim.
    await user.tab();
    await user.tab();
    await user.tab();
    expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus();

    await user.tab({ shift: true });
    expect(screen.getByRole('button', { name: 'Save' })).toHaveFocus();
  });

  it('wraps both directions from a programmatically focused message or lost focus', async () => {
    const user = userEvent.setup();
    render(
      <>
        <button>Background action</button>
        <Modal
          open
          dismissible={false}
          title="Review"
          onClose={vi.fn()}
          footer={<button>Continue</button>}
        >
          <p tabIndex={-1}>Review the updated content.</p>
          <button>First action</button>
        </Modal>
      </>,
    );
    const first = screen.getByRole('button', { name: 'First action' });
    const last = screen.getByRole('button', { name: 'Continue' });
    const message = screen.getByText('Review the updated content.');
    const background = screen.getByText('Background action');
    for (const node of [message, background]) {
      node.focus();
      await user.tab({ shift: true });
      expect(last).toHaveFocus();
      node.focus();
      await user.tab();
      expect(first).toHaveFocus();
    }
    await user.tab({ shift: true });
    expect(last).toHaveFocus();
  });

  it('tabs to neighboring controls from a message in the middle of the dialog', async () => {
    const user = userEvent.setup();
    render(
      <Modal open title="Review" onClose={vi.fn()} footer={<button>Continue</button>}>
        <button>Open documents</button>
        <p tabIndex={-1}>Review the updated content.</p>
        <button>Refresh documents</button>
      </Modal>,
    );
    const message = screen.getByText('Review the updated content.');

    message.focus();
    await user.tab({ shift: true });
    expect(screen.getByRole('button', { name: 'Open documents' })).toHaveFocus();

    message.focus();
    await user.tab();
    expect(screen.getByRole('button', { name: 'Refresh documents' })).toHaveFocus();
  });

  it('contains keyboard focus when every dialog action is disabled', async () => {
    const user = userEvent.setup();
    render(
      <>
        <button>Background action</button>
        <Modal
          open
          dismissible={false}
          title="Waiting"
          onClose={vi.fn()}
          footer={<button disabled>Continue</button>}
        >
          <p>Waiting for the result.</p>
        </Modal>
      </>,
    );
    const panel = screen.getByRole('dialog');
    expect(panel).toHaveFocus();
    for (const shift of [false, true]) {
      await user.tab({ shift });
      expect(panel).toHaveFocus();
    }
  });

  it('gives the active modal precedence over a drawer and restores the drawer afterward', async () => {
    const user = userEvent.setup();
    const closeDrawer = vi.fn();
    function Drawer() {
      const ref = useRef<HTMLDivElement>(null);
      usePlateFocus(ref, closeDrawer);
      return (
        <div ref={ref} role="dialog" aria-label="Drawer" aria-modal="true" tabIndex={-1}>
          <button>Drawer control</button>
        </div>
      );
    }
    function Layers({ modal, drawer }: { modal: boolean; drawer: boolean }) {
      return (
        <>
          <button>Background action</button>
          <Modal open={modal} dismissible={false} title="Review" onClose={vi.fn()}>
            <button>Review action</button>
          </Modal>
          {drawer && <Drawer />}
        </>
      );
    }
    const view = render(<Layers modal drawer={false} />);
    const review = screen.getByRole('button', { name: 'Review action' });
    expect(review).toHaveFocus();
    view.rerender(<Layers modal drawer />);
    expect(review).toHaveFocus();
    const drawer = screen.getByText('Drawer control');
    for (const target of [drawer, screen.getByText('Background action')]) {
      target.focus();
      await user.tab();
      expect(review).toHaveFocus();
    }
    drawer.focus();
    await user.keyboard('{Escape}');
    expect(closeDrawer).not.toHaveBeenCalled();
    await act(async () => view.rerender(<Layers modal={false} drawer />));
    expect(drawer).toHaveFocus();
    await user.tab({ shift: true });
    expect(drawer).toHaveFocus();
  });

  it('keeps focus on the destination when closing a drawer commits navigation', () => {
    function Navigation({ open }: { open: boolean }) {
      const drawer = useRef<HTMLDivElement>(null);
      const opener = useRef<HTMLButtonElement>(null);
      const destination = useRef<HTMLHeadingElement>(null);
      usePlateFocus(drawer, vi.fn(), open, () => opener.current);
      useLayoutEffect(() => {
        if (!open) destination.current?.focus();
      }, [open]);
      return (
        <>
          <button ref={opener}>Open navigation</button>
          <div ref={drawer} hidden={!open}>
            <button>Navigate</button>
          </div>
          {!open && (
            <h1 ref={destination} tabIndex={-1}>
              Destination
            </h1>
          )}
        </>
      );
    }
    const { rerender } = render(<Navigation open />);
    expect(screen.getByRole('button', { name: 'Navigate' })).toHaveFocus();
    rerender(<Navigation open={false} />);
    expect(screen.getByRole('heading', { name: 'Destination' })).toHaveFocus();
  });

  it('keeps focus inside a controlled field when its owner re-renders', async () => {
    const user = userEvent.setup();

    function ControlledDialog() {
      const [value, setValue] = useState('');
      return (
        <Modal open title="Edit" onClose={() => undefined}>
          <label>
            Title
            <input value={value} onChange={(event) => setValue(event.target.value)} />
          </label>
        </Modal>
      );
    }

    render(<ControlledDialog />);
    const title = screen.getByLabelText('Title');
    await user.click(title);
    await user.type(title, 'One retained title');

    expect(title).toHaveFocus();
    expect(title).toHaveValue('One retained title');
  });

  it('returns focus to whatever opened it', async () => {
    const opener = document.createElement('button');
    opener.textContent = 'opener';
    document.body.append(opener);
    opener.focus();

    const { unmount } = render(
      <Modal open title="Sized" onClose={vi.fn()}>
        <button type="button">inside</button>
      </Modal>,
    );
    expect(screen.getByRole('button', { name: 'Close' })).toHaveFocus();

    unmount();
    await waitFor(() => expect(opener).toHaveFocus());
    opener.remove();
  });

  it('renders without a footer when a surface has no actions', () => {
    render(
      <Modal open title="Read only" onClose={vi.fn()}>
        <p>Nothing to do here.</p>
      </Modal>,
    );
    expect(screen.getByRole('dialog')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
  });
});

describe('the dialog shell', () => {
  it('keeps every dialog centered inside the same 20% viewport margins', () => {
    const css = readFileSync(resolve(process.cwd(), 'src/ui/Modal.css'), 'utf8');
    expect(css).toMatch(/\.react-aria-ModalOverlay\s*\{[^}]*align-items: center/);
    expect(css).toMatch(/\.react-aria-ModalOverlay\s*\{[^}]*justify-content: center/);
    expect(css).toMatch(/\.react-aria-ModalOverlay\s*\{[^}]*padding: 20vh 20vw/);
    expect(css).toMatch(/\.react-aria-ModalOverlay\s*\{[^}]*padding-block: 20dvh/);
    expect(css).toMatch(/\.react-aria-Dialog\s*\{[^}]*box-sizing: border-box/);
    expect(css).toMatch(/\.react-aria-Dialog\s*\{[^}]*width: min\(700px, 60vw\)/);
    expect(css).toMatch(/\.react-aria-Dialog\s*\{[^}]*max-width: 60vw/);
    expect(css).toMatch(/\.react-aria-Dialog\s*\{[^}]*max-height: 60dvh/);
    expect(css).toMatch(/\.react-aria-Dialog\s*\{[^}]*border-radius: 16px/);
    expect(css).toMatch(/\.modal__body\s*\{[^}]*overflow: auto/);
    expect(css).not.toMatch(/\.modal--wide(?:st)?\s*\{/);
  });

  it('gives a phone the full width less a 16px gutter', () => {
    const css = readFileSync(resolve(process.cwd(), 'src/ui/Modal.css'), 'utf8');
    const phone = css.slice(css.indexOf('@media (max-width: 480px) {'));
    expect(phone).toMatch(/\.react-aria-ModalOverlay\s*\{[^}]*padding-inline: 16px/);
    expect(phone).toMatch(/\.react-aria-Dialog\s*\{[^}]*width: 100%[^}]*max-width: 100%/);
  });

  it('lets a phone dialog use the full height less a 16px gutter', () => {
    const css = readFileSync(resolve(process.cwd(), 'src/ui/Modal.css'), 'utf8');
    const phone = css.slice(css.indexOf('@media (max-width: 480px) {'));
    expect(phone).toMatch(/\.react-aria-ModalOverlay\s*\{[^}]*padding-block: 16px/);
    expect(phone).toMatch(/\.react-aria-Dialog\s*\{[^}]*max-height: calc\(100dvh - 32px\)/);
  });

  it.each([undefined, 'modal--wide', 'modal--widest'])(
    'uses the shared card and scrolling content for legacy placement %s',
    (placement) => {
      render(
        <Modal open title="Shared dialog" placement={placement} onClose={vi.fn()}>
          <p>Long content remains within the shared body.</p>
        </Modal>,
      );
      const dialog = screen.getByRole('dialog', { name: 'Shared dialog' });
      expect(dialog).toHaveClass('react-aria-Dialog');
      expect(
        screen.getByText('Long content remains within the shared body.').parentElement,
      ).toHaveClass('modal__body');
    },
  );

  it('portals out of the page, and stops it scrolling underneath', () => {
    // An ancestor that establishes a stacking context leaves sticky page
    // chrome floating above the mask, and no z-index here can reach past it.
    const host = document.createElement('div');
    document.body.append(host);
    const { unmount } = render(
      <Modal open title="Sized" onClose={vi.fn()}>
        <p>body</p>
      </Modal>,
      { container: host },
    );
    // Out of whatever rendered it, and directly on the body.
    expect(screen.getByRole('dialog').closest('.react-aria-ModalOverlay')?.parentElement).toBe(
      document.body,
    );
    expect(host.contains(screen.getByRole('dialog'))).toBe(false);
    expect(document.documentElement.style.overflow).toBe('hidden');

    unmount();
    host.remove();
    // And gives it back, or the page stays frozen after the dialog leaves.
    expect(document.documentElement.style.overflow).not.toBe('hidden');
  });

  it('renders nothing at all when closed', () => {
    // Not merely hidden: a closed dialog that is still mounted keeps its
    // focus trap armed and steals focus from the page behind it.
    render(
      <Modal open={false} title="Sized" onClose={vi.fn()}>
        <button type="button">inside</button>
      </Modal>,
    );
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.queryByRole('button', { name: 'inside' })).toBeNull();
  });

  it('is the only shell in the tree', () => {
    // The parts that are easy to get wrong — the focus trap, the return of
    // focus, Escape, the mask click — are the parts nobody notices are
    // missing. There were two implementations once and one trapped nothing,
    // so this asserts that only one declares the shell.
    const shells = readdirSync(resolve(process.cwd(), 'src'), { recursive: true })
      .filter((name) => typeof name === 'string' && name.endsWith('.css'))
      .map((name) => [name, readFileSync(resolve(process.cwd(), 'src', name as string), 'utf8')])
      .filter(([, css]) => (css as string).includes('.react-aria-ModalOverlay {'))
      .map(([name]) => name);
    expect(shells).toEqual(['ui/Modal.css']);
  });
});

it.each([undefined, 'sections'] as const)(
  'retains a %s editor without a closed focus trap or scroll lock',
  async (layout) => {
    const user = userEvent.setup();
    const renderDialog = (open: boolean) => (
      <Modal open={open} keepMounted layout={layout} title="Retained editor" onClose={vi.fn()}>
        <input aria-label="Draft" defaultValue="" />
      </Modal>
    );
    const { rerender, unmount } = render(renderDialog(true));
    const input = screen.getByRole('textbox', { name: 'Draft' });
    await user.type(input, 'Keep this uncertain edit');
    await act(async () => rerender(renderDialog(false)));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(document.documentElement.style.overflow).not.toBe('hidden');
    expect(input.closest('.react-aria-ModalOverlay')).toHaveAttribute('inert');
    await act(async () => rerender(renderDialog(true)));
    expect(screen.getByRole('textbox', { name: 'Draft' })).toBe(input);
    expect(input).toHaveValue('Keep this uncertain edit');
    unmount();
    expect(document.documentElement.style.overflow).not.toBe('hidden');
  },
);

it('dismisses an inline nested disclosure on first Escape before closing the enclosing dialog', async () => {
  const user = userEvent.setup();
  const onCloseModal = vi.fn();

  function NestedDisclosure({ onClose }: { readonly onClose: () => void }) {
    const ref = useRef<HTMLElement>(null);
    useEscapeDismiss(ref, onClose, true);
    return (
      <section ref={ref} aria-label="Inline details">
        <button type="button" onClick={onClose}>
          Close details
        </button>
      </section>
    );
  }

  function Subject() {
    const [detailsOpen, setDetailsOpen] = useState(true);
    return (
      <Modal open title="Outer dialog" onClose={onCloseModal}>
        <button type="button">Outer control</button>
        {detailsOpen ? <NestedDisclosure onClose={() => setDetailsOpen(false)} /> : null}
      </Modal>
    );
  }

  render(<Subject />);
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('region', { name: 'Inline details' })).not.toBeInTheDocument();
  expect(onCloseModal).not.toHaveBeenCalled();

  await user.keyboard('{Escape}');
  expect(onCloseModal).toHaveBeenCalledOnce();
});
