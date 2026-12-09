import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { StrictMode, useState } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { CommandMenu, filterCommands, type Command } from './CommandMenu';
import { useCommandShortcut } from './useCommandShortcut';

function commands(run = vi.fn()): Command[] {
  return [
    {
      id: 'a1',
      group: 'Agents',
      label: 'Prove lemma',
      meta: 'trureturing · lab',
      hint: 'Working',
      searchTerms: ['agt_lemma'],
      run,
    },
    {
      id: 'a2',
      group: 'Agents',
      label: 'Refactor tactics',
      meta: 'tactics · lab',
      hint: 'Ready',
      searchTerms: ['agt_tactics'],
      run,
    },
    { id: 's1', group: 'Sandboxes', label: 'lab', hint: 'Live', run },
    { id: 'go', group: 'Go to', label: 'Docs', run },
  ];
}

describe('filterCommands', () => {
  it('returns everything for an empty query', () => {
    expect(filterCommands(commands(), '  ')).toHaveLength(4);
  });

  it('matches every word across label, meta, hint and group', () => {
    expect(filterCommands(commands(), 'lab working').map(({ id }) => id)).toEqual(['a1']);
    expect(filterCommands(commands(), 'SANDBOXES').map(({ id }) => id)).toEqual(['s1']);
  });

  it('returns nothing when a word matches nothing', () => {
    expect(filterCommands(commands(), 'lemma nowhere')).toEqual([]);
  });

  it('matches canonical terms with the same whitespace, case and multiword rules', () => {
    expect(filterCommands(commands(), '  AGT_LEMMA  ').map(({ id }) => id)).toEqual(['a1']);
    expect(filterCommands(commands(), 'tactics agt_tac ready').map(({ id }) => id)).toEqual(['a2']);
    expect(filterCommands(commands(), 'lemma agt_tactics')).toEqual([]);
    expect(filterCommands(commands(), 'a1')).toEqual([]);
  });

  it('caps the list so a large hierarchy stays scannable', () => {
    const many = Array.from({ length: 100 }, (_, index) => ({
      id: String(index),
      group: 'Agents',
      label: `Agent ${String(index)}`,
      searchTerms: [`agt_local_${String(index)}`],
      run: vi.fn(),
    }));
    expect(filterCommands(many, '')).toHaveLength(60);
    expect(filterCommands(many, 'Agent')).toHaveLength(60);
    expect(filterCommands(many, 'agt_local_99').map(({ id }) => id)).toEqual(['99']);
  });
});

describe('CommandMenu', () => {
  it('focuses the field, filters as you type and runs the chosen command', async () => {
    const run = vi.fn();
    const onClose = vi.fn();
    const actor = userEvent.setup();
    render(<CommandMenu open onClose={onClose} commands={commands(run)} />);
    const field = screen.getByRole('combobox', { name: 'Search commands' });
    expect(field).toHaveFocus();
    expect(screen.getByRole('group', { name: 'Agents' })).toBeInTheDocument();
    await actor.type(field, 'tactics');
    const options = screen.getAllByRole('option');
    expect(options).toHaveLength(1);
    expect(options[0]).toHaveTextContent('Refactor tactics');
    expect(options[0]).toHaveAttribute('aria-selected', 'true');
    await actor.keyboard('{Enter}');
    expect(onClose).toHaveBeenCalledOnce();
    expect(run).toHaveBeenCalledOnce();
  });

  it('moves the active option with the arrow keys and wraps', async () => {
    const actor = userEvent.setup();
    render(<CommandMenu open onClose={vi.fn()} commands={commands()} />);
    const field = screen.getByRole('combobox', { name: 'Search commands' });
    const active = () =>
      document.getElementById(field.getAttribute('aria-activedescendant') ?? '')?.textContent;
    expect(active()).toContain('Prove lemma');
    await actor.keyboard('{ArrowDown}');
    expect(active()).toContain('Refactor tactics');
    await actor.keyboard('{ArrowUp}{ArrowUp}');
    expect(active()).toContain('Docs');
    await actor.keyboard('{Home}');
    expect(active()).toContain('Prove lemma');
    await actor.keyboard('{End}');
    expect(active()).toContain('Docs');
  });

  it('announces the group name when keyboard focus crosses command groups', async () => {
    const platform = vi.spyOn(navigator, 'platform', 'get').mockReturnValue('MacIntel');
    try {
      const actor = userEvent.setup();
      const run = vi.fn();
      const entries = [
        { id: 'new', group: 'Actions', label: 'New agent', run },
        { id: 'usage', group: 'Actions', label: 'Usage', run },
        { id: 'go', group: 'Go to', label: 'Docs', run },
      ];
      render(<CommandMenu open onClose={vi.fn()} commands={entries} />);
      expect(screen.getByRole('group', { name: 'Actions' })).toHaveTextContent('Actions');
      expect(screen.getByRole('group', { name: 'Go to' })).toHaveTextContent('Go to');

      await actor.keyboard('{ArrowDown}{ArrowDown}');
      const announcements = () =>
        document.querySelector('[data-live-announcer] [aria-live="assertive"]');
      await waitFor(() =>
        expect(announcements()?.textContent).toMatch(/Entered group Go to, [^.]+\. Docs/),
      );
      await actor.keyboard('{ArrowUp}');
      expect(announcements()?.textContent).toMatch(/Entered group Actions, [^.]+\. Usage/);
      expect(announcements()?.textContent).not.toMatch(/Entered group\s*,/);
    } finally {
      platform.mockRestore();
    }
  });

  it('keeps the initial highlight on the first drawn option as navigation arrives', async () => {
    const entries = commands().map((command) => ({ ...command, run: vi.fn() }));
    const onClose = vi.fn();
    const actor = userEvent.setup();
    const { rerender } = render(<CommandMenu open onClose={onClose} commands={entries.slice(2)} />);
    expect(screen.getAllByRole('option')[0]).toHaveAttribute('aria-selected', 'true');
    rerender(<CommandMenu open onClose={onClose} commands={entries} />);
    expect(screen.getAllByRole('option')[0]).toHaveAttribute('aria-selected', 'true');
    await actor.keyboard('{Enter}');
    expect(entries[0]?.run).toHaveBeenCalledOnce();
    expect(entries[2]?.run).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('says so when nothing matches and runs nothing on Enter', async () => {
    const run = vi.fn();
    const actor = userEvent.setup();
    render(<CommandMenu open onClose={vi.fn()} commands={commands(run)} />);
    await actor.type(screen.getByRole('combobox', { name: 'Search commands' }), 'zzz');
    const status = screen.getByRole('status');
    expect(status).toHaveTextContent('No results.');
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    await actor.keyboard('{Enter}{Enter}');
    expect(screen.getByRole('status')).toBe(status);
    expect(run).not.toHaveBeenCalled();
  });

  it.each(['lab', 'zzz-no-match'])(
    'leaves selection shortcuts to the input for %s',
    async (query) => {
      const actor = userEvent.setup();
      render(<CommandMenu open onClose={vi.fn()} commands={commands()} />);
      const field = screen.getByRole('combobox', { name: 'Search commands' });
      await actor.type(field, query);
      const active = field.getAttribute('aria-activedescendant');
      for (const key of ['Home', 'End']) {
        expect(fireEvent.keyDown(field, { key, shiftKey: true })).toBe(true);
        expect(field.getAttribute('aria-activedescendant')).toBe(active);
      }
      expect(field).toHaveFocus();
    },
  );

  it('runs a command chosen with the pointer', async () => {
    const run = vi.fn();
    const actor = userEvent.setup();
    render(<CommandMenu open onClose={vi.fn()} commands={commands(run)} />);
    const sandboxes = screen.getByRole('group', { name: 'Sandboxes' });
    await actor.click(within(sandboxes).getByRole('option', { name: /lab/ }));
    expect(run).toHaveBeenCalledOnce();
  });

  it('closes on Escape', async () => {
    const onClose = vi.fn();
    const actor = userEvent.setup();
    render(<CommandMenu open onClose={onClose} commands={commands()} />);
    await actor.keyboard('{Escape}');
    expect(onClose).toHaveBeenCalled();
  });

  it('finds a hidden search term without adding it to the row and ignores composing Enter', async () => {
    const run = vi.fn();
    const onClose = vi.fn();
    render(<CommandMenu open onClose={onClose} commands={commands(run)} />);
    const field = screen.getByRole('combobox', { name: 'Search commands' });
    await userEvent.type(field, 'AGT_LEMMA');
    expect(screen.getAllByRole('option')).toHaveLength(1);
    expect(screen.getByRole('option')).toHaveTextContent('Prove lemma');
    expect(screen.getByRole('option')).not.toHaveTextContent('agt_lemma');
    fireEvent.keyDown(field, { key: 'Enter', isComposing: true });
    expect(run).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    await userEvent.keyboard('{Enter}');
    expect(run).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('closes the dialog and runs a route command exactly once', async () => {
    const run = vi.fn();
    function Harness() {
      const [open, setOpen] = useState(true);
      return (
        <CommandMenu
          open={open}
          onClose={() => setOpen(false)}
          commands={[{ id: 'route', label: 'Destination', group: 'Go to', navigates: true, run }]}
        />
      );
    }
    render(
      <StrictMode>
        <Harness />
      </StrictMode>,
    );
    await userEvent.keyboard('{Enter}');
    expect(run).toHaveBeenCalledOnce();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('prepares a matching search destination without activating it', async () => {
    const prepare = vi.fn();
    const run = vi.fn();
    render(
      <CommandMenu
        open
        onClose={vi.fn()}
        commands={[{ id: 'route', label: 'Destination', group: 'Go to', prepare, run }]}
      />,
    );
    expect(prepare).not.toHaveBeenCalled();
    await userEvent.type(screen.getByRole('combobox', { name: 'Search commands' }), 'Destination');
    expect(prepare).toHaveBeenCalled();
    expect(run).not.toHaveBeenCalled();
    prepare.mockClear();
    await userEvent.type(screen.getByRole('combobox', { name: 'Search commands' }), ' missing');
    prepare.mockClear();
    await userEvent.keyboard('{Enter}');
    expect(prepare).not.toHaveBeenCalled();
    expect(run).not.toHaveBeenCalled();
  });

  it('reopens after route handoff without replaying the command or retaining its query', async () => {
    const run = vi.fn();
    function Harness() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button onClick={() => setOpen(true)}>Search</button>
          <CommandMenu
            open={open}
            onClose={() => setOpen(false)}
            commands={[{ id: 'route', label: 'Destination', group: 'Go to', navigates: true, run }]}
          />
        </>
      );
    }
    render(<Harness />);
    const actor = userEvent.setup();
    const opener = screen.getByRole('button', { name: 'Search' });
    await actor.click(opener);
    await actor.type(screen.getByRole('combobox'), 'Destination{Enter}');
    expect(run).toHaveBeenCalledOnce();
    expect(screen.queryByRole('dialog')).toBeNull();
    await actor.click(opener);
    expect(screen.getByRole('combobox')).toHaveValue('');
    await actor.keyboard('{Escape}');
    expect(run).toHaveBeenCalledOnce();
    await waitFor(() => expect(opener).toHaveFocus());
    await actor.click(opener);
    await actor.keyboard('{Enter}');
    expect(run).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('draws nothing while closed', () => {
    render(<CommandMenu open={false} onClose={vi.fn()} commands={commands()} />);
    expect(screen.queryByRole('dialog')).toBeNull();
  });
});

describe('useCommandShortcut', () => {
  function Harness({ enabled = true }: { readonly enabled?: boolean }) {
    const [count, setCount] = useState(0);
    useCommandShortcut(() => setCount((value) => value + 1), enabled);
    return <output>{count}</output>;
  }

  it('toggles on Cmd+K and Ctrl+K', () => {
    render(<Harness />);
    fireEvent.keyDown(window, { key: 'k', metaKey: true });
    fireEvent.keyDown(window, { key: 'K', ctrlKey: true });
    expect(screen.getByRole('status')).toHaveTextContent('2');
  });

  it.each(['Macintosh', 'Windows'])('respects native text editing on %s', (platform) => {
    const userAgent = vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(platform);
    try {
      render(
        <>
          <Harness />
          <input aria-label="Channel name" />
          <textarea aria-label="Description" />
        </>,
      );
      for (const name of ['Channel name', 'Description']) {
        const field = screen.getByRole('textbox', { name });
        field.focus();
        expect(fireEvent.keyDown(field, { key: 'k', ctrlKey: true })).toBe(
          platform === 'Macintosh',
        );
      }
      expect(fireEvent.keyDown(document.activeElement!, { key: 'k', metaKey: true })).toBe(false);
      expect(screen.getByRole('status')).toHaveTextContent(platform === 'Macintosh' ? '1' : '3');
    } finally {
      userAgent.mockRestore();
    }
  });

  it('ignores plain K, other chords and IME composition', () => {
    render(<Harness />);
    fireEvent.keyDown(window, { key: 'k' });
    fireEvent.keyDown(window, { key: 'k', metaKey: true, shiftKey: true });
    fireEvent.keyDown(window, { key: 'j', metaKey: true });
    fireEvent.keyDown(window, { key: 'k', metaKey: true, isComposing: true });
    expect(screen.getByRole('status')).toHaveTextContent('0');
  });

  it('listens to nothing while disabled', () => {
    render(<Harness enabled={false} />);
    fireEvent.keyDown(window, { key: 'k', metaKey: true });
    expect(screen.getByRole('status')).toHaveTextContent('0');
  });
});
