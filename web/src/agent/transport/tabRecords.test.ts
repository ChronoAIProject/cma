import { describe, expect, it, vi } from 'vitest';
import { agentTransportJournal, clearAgentTransport } from './journal';
import { IdentityChangedError } from './identity';
import { tabRecords, type TabStorage } from './tabRecords';

function storage(initial: Record<string, string> = {}) {
  const values = new Map(Object.entries(initial));
  return {
    get length() {
      return values.size;
    },
    key: vi.fn((index: number) => [...values.keys()][index] ?? null),
    getItem: vi.fn((key: string) => values.get(key) ?? null),
    setItem: vi.fn((key: string, value: string) => void values.set(key, value)),
    removeItem: vi.fn((key: string) => void values.delete(key)),
  } satisfies TabStorage;
}

describe('tab records', () => {
  it('reads a group once and answers from memory', () => {
    const tab = storage({ 'group:a': '1', 'other:a': '2' });
    const records = tabRecords(tab, 'group:');
    records.load();
    tab.getItem.mockClear();
    expect(records.remembered.getItem('group:a')).toBe('1');
    expect(records.remembered.getItem('group:b')).toBeNull();
    expect(records.remembered.getItem('other:a')).toBeNull();
    expect(tab.getItem).not.toHaveBeenCalled();
  });

  it('remembers what passes through and not what storage refused', () => {
    const tab = storage();
    const { stored, remembered } = tabRecords(tab, 'group:');
    stored.setItem('group:a', '1');
    expect(remembered.getItem('group:a')).toBe('1');
    tab.setItem.mockImplementationOnce(() => {
      throw new Error('full');
    });
    expect(() => stored.setItem('group:a', '2')).toThrow('full');
    expect(remembered.getItem('group:a')).toBe('1');
    stored.removeItem('group:a');
    expect(remembered.getItem('group:a')).toBeNull();
  });
});

describe('saved commands', () => {
  const open = (tab: TabStorage, user = 'alice') => {
    const journal = agentTransportJournal(tab, user, 'agt_1');
    journal.select(true);
    return journal;
  };

  it('shows each write at once without reading storage', () => {
    const tab = storage();
    const journal = open(tab);
    const input = journal.retain('Do this');
    tab.getItem.mockClear();
    expect(journal.saved.read()).toEqual(input);
    expect(journal.saved.selected()).toBe('responses_v2');
    expect(journal.saved.readControl()).toBeNull();
    expect(journal.saved.interruption.read()).toBeNull();
    expect(journal.saved.queuedInputs.read()).toEqual([]);
    expect(tab.getItem).not.toHaveBeenCalled();
    journal.accepted(input.key, { responseId: 'resp_1', commandId: 'cmd_1' });
    expect(journal.saved.read()?.state).toBe('accepted');
  });

  it('finds the records of an earlier page when a conversation opens', () => {
    const tab = storage();
    const { key } = open(tab).retain('Do this');
    const copy = storage(
      Object.fromEntries(
        Array.from({ length: tab.length }, (_, index) => {
          const name = tab.key(index)!;
          return [name, tab.getItem(name)!];
        }),
      ),
    );
    expect(open(copy).saved.read()?.key).toBe(key);
  });

  it('shows nothing of an account that signed out, even if storage keeps the records', () => {
    const tab = storage();
    const journal = open(tab);
    journal.retain('Do this');
    tab.removeItem.mockImplementation(() => {
      throw new Error('denied');
    });
    expect(() => clearAgentTransport(tab)).toThrow('denied');
    expect(() => journal.saved.read()).toThrow(IdentityChangedError);
  });

  it('refuses the handles of the previous account after another one signs in', () => {
    const tab = storage();
    const before = open(tab);
    before.retain('Do this');
    const after = open(tab, 'bob');
    expect(after.saved.read()).toBeNull();
    expect(() => before.saved.read()).toThrow(IdentityChangedError);
    expect(() => before.read()).toThrow(IdentityChangedError);
  });
});
