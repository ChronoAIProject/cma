import { useRef, useState } from 'react';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { Modal } from './Modal';

function RetainedEditor() {
  const [open, setOpen] = useState(false);
  const [route, setRoute] = useState(0);
  const [draft, setDraft] = useState('');
  return (
    <>
      <button key={route} onClick={() => setOpen(true)}>
        Open route {route}
      </button>
      <button
        onClick={() => {
          setOpen(false);
          setRoute((value) => value + 1);
        }}
      >
        Navigate
      </button>
      <Modal keepMounted open={open} title="Draft editor" onClose={() => setOpen(false)}>
        <input
          aria-label="Draft"
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
        />
      </Modal>
    </>
  );
}

describe('retained modal return focus', () => {
  it('returns to each connected opener and retains the same editor across close and reopen', async () => {
    const user = userEvent.setup();
    render(<RetainedEditor />);
    const first = screen.getByRole('button', { name: 'Open route 0' });
    await user.click(first);
    const input = screen.getByRole('textbox', { name: 'Draft' });
    await user.type(input, 'Preserved edit');
    await user.keyboard('{Escape}');
    await waitFor(() => expect(first).toHaveFocus());
    await user.click(first);
    expect(screen.getByRole('textbox', { name: 'Draft' })).toBe(input);
    expect(input).toHaveValue('Preserved edit');
    await user.click(screen.getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(first).toHaveFocus());
    await user.click(screen.getByRole('button', { name: 'Navigate' }));
    const second = screen.getByRole('button', { name: 'Open route 1' });
    await user.click(second);
    await user.keyboard('{Escape}');
    await waitFor(() => expect(second).toHaveFocus());
    expect(input).toHaveValue('Preserved edit');
  });

  it('does not move focus into a removed route when navigation closes the retained editor', async () => {
    const user = userEvent.setup();
    render(<RetainedEditor />);
    const opener = screen.getByRole('button', { name: 'Open route 0' });
    const navigate = screen.getByRole('button', { name: 'Navigate' });
    await user.click(opener);
    const input = screen.getByRole('textbox', { name: 'Draft' });
    await user.type(input, 'Still here');
    fireEvent.click(navigate);
    expect(opener.isConnected).toBe(false);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    const next = screen.getByRole('button', { name: 'Open route 1' });
    next.focus();
    await waitFor(() => expect(next).toHaveFocus());
    await user.click(next);
    expect(screen.getByRole('textbox', { name: 'Draft' })).toBe(input);
    expect(input).toHaveValue('Still here');
    await user.keyboard('{Escape}');
    await waitFor(() => expect(next).toHaveFocus());
  });
});

it.each([true, false])(
  'honors a replacement return target when available=%s',
  async (available) => {
    function ReplacedRoute() {
      const [open, setOpen] = useState(false);
      const [replaced, setReplaced] = useState(false);
      const replacement = useRef<HTMLButtonElement>(null);
      return (
        <>
          {!replaced && <button onClick={() => setOpen(true)}>Open editor</button>}
          <button ref={replacement}>Current route</button>
          <Modal
            open={open}
            keepMounted
            title="Editor"
            onClose={() => setOpen(false)}
            getReturnFocus={() => (available ? replacement.current : null)}
          >
            <button
              onClick={() => {
                setReplaced(available);
                setOpen(false);
              }}
            >
              Finish edit
            </button>
          </Modal>
        </>
      );
    }
    const user = userEvent.setup();
    render(<ReplacedRoute />);
    const opener = screen.getByRole('button', { name: 'Open editor' });
    await user.click(opener);
    await user.click(screen.getByRole('button', { name: 'Finish edit' }));
    const target = available ? screen.getByRole('button', { name: 'Current route' }) : opener;
    await waitFor(() => expect(target).toHaveFocus());
    expect(opener.isConnected).toBe(!available);
  },
);
