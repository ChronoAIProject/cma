import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { ShareRecipientSearch } from './ShareRecipientSearch';
import { Modal } from './Modal';

const people = [
  { subject: 'person-a', display_name: 'Example A' },
  { subject: 'person-b', display_name: 'Example B' },
];
type Person = (typeof people)[number];
type Search = (text: string, signal: AbortSignal) => Promise<readonly Person[]>;

function Harness({ search, onClose = vi.fn() }: { search: Search; onClose?: () => void }) {
  const [value, setValue] = useState<readonly Person[]>([]);
  return (
    <Modal open title="Share" onClose={onClose}>
      <ShareRecipientSearch search={search} value={value} onChange={setValue} disabled={false} />
      <button type="button">Submit sharing</button>
    </Modal>
  );
}

describe('ShareRecipientSearch keyboard behavior', () => {
  it('cancels a superseded lookup and announces the current result in the same region', async () => {
    let resolveOld!: (items: readonly Person[]) => void;
    const search = vi
      .fn<Search>()
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveOld = resolve;
          }),
      )
      .mockResolvedValueOnce([]);
    const actor = userEvent.setup();
    render(<Harness search={search} />);
    const input = screen.getByRole('combobox', { name: 'Find share recipients' });
    await actor.type(input, 'ex');
    const status = screen.getByRole('status');
    expect(status).toHaveTextContent('Finding people…');
    await waitFor(() => expect(search).toHaveBeenCalledOnce());
    const oldSignal = search.mock.calls[0]?.[1];
    expect(oldSignal?.aborted).toBe(false);

    await actor.type(input, 'a');
    expect(oldSignal?.aborted).toBe(true);
    await act(async () => resolveOld(people));
    expect(screen.queryByRole('option')).not.toBeInTheDocument();
    await waitFor(() => expect(status).toHaveTextContent('No matching people.'));
    expect(screen.getByRole('status')).toBe(status);
  });

  it('selects once, keeps input focus, skips disabled identities and recovers Remove focus', async () => {
    const search = vi.fn<Search>().mockResolvedValue(people);
    const actor = userEvent.setup();
    render(<Harness search={search} />);
    const input = screen.getByRole('combobox', { name: 'Find share recipients' });
    await actor.type(input, 'e');
    expect(search).not.toHaveBeenCalled();
    await actor.type(input, 'x');
    const first = await screen.findByRole('option', { name: /Example A.*Add/ });
    const list = screen.getByRole('listbox', { name: 'Matching people' });
    expect(input).toHaveAttribute('aria-controls', list.id);
    await actor.keyboard('{ArrowDown}');
    expect(input).toHaveAttribute('aria-activedescendant', first.id);
    expect(input).toHaveFocus();
    await actor.keyboard('{Enter}');
    const selected = screen.getByRole('list', { name: 'Selected recipients' });
    expect(within(selected).getAllByRole('listitem')).toHaveLength(1);
    expect(first).toHaveAttribute('aria-disabled', 'true');
    expect(input).toHaveFocus();
    await actor.keyboard('{ArrowDown}{Enter}');
    expect(within(selected).getAllByRole('listitem')).toHaveLength(2);
    await actor.keyboard('{Enter}');
    expect(within(selected).getAllByRole('listitem')).toHaveLength(2);
    await actor.tab();
    const removeA = within(selected).getByRole('button', { name: 'Remove Example A' });
    expect(removeA).toHaveFocus();
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    await actor.keyboard('{Enter}');
    expect(within(selected).getByRole('button', { name: 'Remove Example B' })).toHaveFocus();
    await actor.keyboard('{Enter}');
    expect(input).toHaveFocus();
    expect(screen.queryByRole('list', { name: 'Selected recipients' })).not.toBeInTheDocument();
    await actor.tab();
    expect(screen.getByRole('button', { name: 'Submit sharing' })).toHaveFocus();
  });

  it('dismisses a pending lookup before the enclosing modal and ignores its late reply', async () => {
    let resolve!: (items: readonly Person[]) => void;
    const search = vi.fn<Search>().mockImplementation(
      () =>
        new Promise((done) => {
          resolve = done;
        }),
    );
    const onClose = vi.fn();
    const actor = userEvent.setup();
    render(<Harness search={search} onClose={onClose} />);
    const input = screen.getByRole('combobox', { name: 'Find share recipients' });
    await actor.type(input, 'example');
    await waitFor(() => expect(search).toHaveBeenCalledOnce());
    await actor.keyboard('{Escape}');
    expect(onClose).not.toHaveBeenCalled();
    expect(input).toHaveValue('example');
    await act(async () => resolve(people));
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(input).toHaveAttribute('aria-expanded', 'false');
    await actor.keyboard('{Escape}');
    expect(onClose).toHaveBeenCalledOnce();
  });
});
