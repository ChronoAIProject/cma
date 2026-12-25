import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetAsyncStatusAnnouncements } from '../../ui/asyncStatus.fixture';
import { noInput, type Delivery, type EndedInput, type Input, type OwnMessage } from './input';
import { InputMessages } from './InputMessages';

afterEach(() => {
  vi.restoreAllMocks();
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
  Reflect.deleteProperty(navigator, 'clipboard');
});

const message = (id: string, delivery: Delivery): OwnMessage => ({
  id,
  text: `Text of ${id}`,
  request: { kind: 'message' },
  delivery,
});
const sent = (id: string) => message(id, { phase: 'accepted', commandId: `command-${id}` });
const unconfirmed = (id: string) => message(id, { phase: 'unconfirmed' });
const refused = (id: string) => message(id, { phase: 'refused' });
const having = (...messages: OwnMessage[]): Input => ({ ...noInput, messages });

const HEIGHT = 100;
const ROW = 80;
/** A list that shows one row and a part of the next one. */
function layout() {
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    if (this.tagName !== 'LI') return new DOMRect(0, 0, 100, HEIGHT);
    const list = screen.getByRole('region', { name: 'Message status' });
    const index = [...this.parentElement!.children].indexOf(this);
    return new DOMRect(0, index * ROW - list.scrollTop, 100, ROW);
  });
}
const show = (input: Input) => {
  layout();
  const page = (next: Input) => (
    <>
      <InputMessages box="empty" input={next} onAction={() => {}} find={() => null} />
      <textarea aria-label="Message" />
    </>
  );
  const { rerender } = render(page(input));
  screen.getByRole('textbox').focus();
  return {
    change: (next: Input) => rerender(page(next)),
    scrolled: () => screen.getByRole('region', { name: 'Message status' }).scrollTop,
    scrollTo: (top: number) => {
      screen.getByRole('region', { name: 'Message status' }).scrollTop = top;
    },
  };
};

it('scrolls to a message as soon as it needs a decision, and leaves the page alone', () => {
  const intoView = vi.fn();
  Element.prototype.scrollIntoView = intoView;
  const list = show(having(sent('1'), sent('2'), sent('3')));
  expect(list.scrolled()).toBe(0);
  list.change(having(sent('1'), sent('2'), refused('3')));
  expect(list.scrolled()).toBe(3 * ROW - HEIGHT);
  const row = within(screen.getAllByRole('listitem')[2]!);
  expect(row.getByText('Not sent')).toBeInTheDocument();
  expect(row.getByRole('button', { name: 'Dismiss' })).toBeInTheDocument();
  list.change(having(unconfirmed('1'), sent('2'), refused('3')));
  expect(list.scrolled()).toBe(0);
  expect(screen.getByRole('textbox')).toHaveFocus();
  expect(intoView).not.toHaveBeenCalled();
});

it('starts at the first message that needs a decision', () => {
  expect(show(having(sent('1'), unconfirmed('2'), refused('3'))).scrolled()).toBe(2 * ROW - HEIGHT);
});

it('also shows why a message was not sent whose text is back in the box', () => {
  const list = show(having(sent('1'), sent('2')));
  list.change({ ...having(sent('1'), refused('2')), inBox: '2' });
  expect(list.scrolled()).toBe(2 * ROW - HEIGHT);
});

it('stays where the person scrolled while nothing new needs a decision', () => {
  const list = show(having(unconfirmed('1'), sent('2'), sent('3')));
  list.scrollTo(ROW);
  // The page asks by itself and learns nothing.
  const checking = message('1', { phase: 'checking', automatic: true });
  list.change(having(checking, sent('2'), sent('3')));
  list.change(having(unconfirmed('1'), sent('2'), sent('3'), sent('4')));
  expect(list.scrolled()).toBe(ROW);
});

it('shows that an action is at work, and takes no second press meanwhile', async () => {
  let done!: () => void;
  const onAction = vi.fn(() => new Promise<void>((resolve) => (done = resolve)));
  const unread = message('1', { phase: 'accepted', commandId: 'command-1', notice: 'unknown' });
  render(
    <InputMessages box="empty" input={having(unread)} onAction={onAction} find={() => null} />,
  );
  const refresh = screen.getByRole('button', { name: 'Refresh status' });
  fireEvent.click(refresh);
  fireEvent.click(refresh);
  expect(onAction.mock.calls).toEqual([['1', 'status']]);
  expect(refresh).toHaveAttribute('aria-busy', 'true');
  await act(async () => done());
  expect(refresh).toHaveAttribute('aria-busy', 'false');
});

it('names a message whose text comes later with the conversation', () => {
  const lost: Delivery = { phase: 'ended', commandId: 'command-1', outcome: 'uncertain' };
  const input = having({ ...message('1', lost), text: '' });
  const page = (next: Input) => (
    <InputMessages box="empty" input={next} onAction={() => {}} find={() => null} />
  );
  const { rerender } = render(page(input));
  expect(screen.getByText('Previously submitted message')).toBeInTheDocument();
  const conversation = [{ sequence: 1, text: 'Hello', commandId: 'command-1' }];
  rerender(page({ ...input, conversation }));
  expect(screen.getByText('Hello')).toBeInTheDocument();
  expect(screen.queryByText('Previously submitted message')).toBeNull();
});

describe('the text of a message that was not sent', () => {
  const button = (name: string) => screen.queryByRole('button', { name });
  const hint = () => screen.queryByText('To restore it, empty the message box first.');
  const onAction = vi.fn();
  beforeEach(() => void onAction.mockClear());
  const page = (box: 'empty' | 'in-use' | 'none', input = having(refused('1'))) => (
    <InputMessages box={box} input={input} onAction={onAction} find={() => null} />
  );

  it('goes back into an empty box only, and the row says why it cannot now', () => {
    const { rerender } = render(page('in-use'));
    expect(button('Restore to draft')).toBeDisabled();
    expect(hint()).toBeInTheDocument();
    rerender(page('empty'));
    expect(hint()).toBeNull();
    fireEvent.click(button('Restore to draft')!);
    expect(onAction.mock.calls).toEqual([['1', 'returned']]);
  });

  it('can be copied while the box is in use, and by a person who may not write', async () => {
    const writeText = vi.fn<(text: string) => Promise<void>>().mockResolvedValue();
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    const { rerender } = render(page('in-use'));
    // The same words are on the screen and, a moment later, in the announcement for screen readers.
    const announced = () => new Promise<void>((done) => setTimeout(done));
    const shown = (text: string | RegExp) => screen.getByText(text, { selector: 'p' });
    const copy = async () => {
      await act(async () => void fireEvent.click(button('Copy message')!));
      await act(announced);
    };
    await copy();
    expect(writeText.mock.calls).toEqual([['Text of 1']]);
    expect(shown('Message text copied.')).toBeInTheDocument();
    writeText.mockRejectedValueOnce(new Error('Not allowed'));
    await copy();
    expect(shown(/^Could not copy\. Select the message text/)).toBeInTheDocument();
    rerender(page('none'));
    expect(button('Copy message')).toBeEnabled();
    expect(button('Restore to draft')).toBeNull();
    expect(hint()).toBeNull();
  });

  it('says in view that it was copied, each time', async () => {
    const clipboard = { writeText: vi.fn().mockResolvedValue(undefined) };
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: clipboard });
    const list = show(having(refused('1'), refused('2')));
    const copy = () =>
      act(
        async () =>
          void fireEvent.click(screen.getAllByRole('button', { name: 'Copy message' })[1]!),
      );
    expect(list.scrolled()).toBe(0);
    await copy();
    expect(list.scrolled()).toBe(2 * ROW - HEIGHT);
    list.scrollTo(0);
    await copy();
    expect(list.scrolled()).toBe(2 * ROW - HEIGHT);
  });

  it('can be copied wherever the line has buttons', () => {
    render(page('empty', having(unconfirmed('1'), sent('2'))));
    expect(screen.getAllByRole('button').map((row) => row.textContent)).toEqual([
      'Try again',
      'Copy message',
      'Dismiss',
    ]);
  });

  it('names what has to happen first at the button that waits for it', () => {
    const { rerender } = render(page('in-use'));
    expect(button('Restore to draft')).toHaveAccessibleDescription(hint()!.textContent!);
    rerender(page('empty'));
    expect(button('Restore to draft')).toHaveAccessibleDescription('');
  });

  it('is offered for no message without a text', () => {
    render(page('in-use', having({ ...refused('1'), text: '' })));
    expect(button('Restore to draft')).toBeDisabled();
    expect(button('Copy message')).toBeNull();
    expect(hint()).toBeNull();
  });
});

describe('the focus', () => {
  const page = (input: Input, mayTakeFocus?: () => boolean) => (
    <>
      <div tabIndex={-1} data-testid="conversation" />
      <InputMessages
        box="empty"
        input={input}
        onAction={() => {}}
        find={(place) =>
          place === 'conversation'
            ? screen.getByTestId('conversation')
            : screen.getByRole('textbox')
        }
        mayTakeFocus={mayTakeFocus}
      />
      <textarea aria-label="Message" />
    </>
  );
  const button = (name: string, position = 0) => screen.getAllByRole('button', { name })[position]!;
  const line = (position: number) =>
    within(screen.getAllByRole('listitem')[position]!).getByRole('article');

  it('goes to the line whose button has left, and stays there', () => {
    const { rerender } = render(page(having(sent('1'), unconfirmed('2'))));
    button('Try again').focus();
    rerender(page(having(sent('1'), message('2', { phase: 'checking' }))));
    expect(line(1)).toHaveFocus();
    rerender(page(having(sent('1'), unconfirmed('2'))));
    expect(line(1)).toHaveFocus();
  });

  it('goes to the next line, the one before, and then to the conversation', () => {
    const { rerender } = render(page(having(refused('1'), refused('2'), refused('3'))));
    button('Dismiss', 1).focus();
    rerender(page(having(refused('1'), refused('3'))));
    expect(line(1)).toHaveFocus();
    expect(line(1)).toHaveTextContent('Text of 3');
    button('Dismiss', 1).focus();
    rerender(page(having(refused('1'))));
    expect(line(0)).toHaveFocus();
    button('Dismiss').focus();
    rerender(page(having()));
    expect(screen.getByTestId('conversation')).toHaveFocus();
  });

  it('goes to the message box with the text', () => {
    const input = having(refused('1'));
    const { rerender } = render(page(input));
    button('Restore to draft').focus();
    rerender(page({ ...input, inBox: '1' }));
    expect(screen.getByRole('textbox')).toHaveFocus();
  });

  it('goes to the reason why a message was refused that was just sent, if nobody uses it', () => {
    const sending = having(message('1', { phase: 'sending' }));
    const [free, used] = [() => true, () => false];
    const { rerender } = render(page(sending, free));
    screen.getByRole('textbox').focus();
    rerender(page({ ...having(refused('1')), inBox: '1' }, free));
    expect(line(0)).toHaveFocus();
    // Once is enough.
    screen.getByRole('textbox').focus();
    rerender(page(having(refused('1')), free));
    expect(screen.getByRole('textbox')).toHaveFocus();
    // The next one: the person writes again.
    rerender(page(sending, used));
    rerender(page(having(refused('1')), used));
    expect(screen.getByRole('textbox')).toHaveFocus();
  });

  it('stays where it is for a refusal from before this page', () => {
    const { rerender } = render(page(having(refused('1'), unconfirmed('2')), () => true));
    screen.getByRole('textbox').focus();
    rerender(page(having(refused('1'), refused('2')), () => true));
    expect(screen.getByRole('textbox')).toHaveFocus();
  });

  it('stays where the person put it', () => {
    const { rerender } = render(page(having(unconfirmed('1'))));
    screen.getByRole('textbox').focus();
    rerender(page(having(message('1', { phase: 'checking' }))));
    rerender(page(having()));
    expect(screen.getByRole('textbox')).toHaveFocus();
  });
});

it('looks like a failure only if the message did not run and nobody wanted that', () => {
  const ended = (outcome: EndedInput): Delivery => ({ phase: 'ended', commandId: 'cmd', outcome });
  const failed = [
    ...(['expired', 'unsent', 'failed', 'access', 'setup'] as const).map(ended),
    { phase: 'refused' } as const,
  ];
  const others = [
    ...(['cancelled', 'uncertain'] as const).map(ended),
    { phase: 'unconfirmed' } as const,
    { phase: 'unknown', because: 'moved-on' } as const,
    { phase: 'accepted', commandId: 'cmd', notice: 'review' } as const,
  ];
  show(having(...[...failed, ...others].map((delivery, index) => message(`${index}`, delivery))));
  const marked = screen.getAllByRole('article').map((row) => row.querySelector('svg') !== null);
  expect(marked).toEqual([...failed.map(() => true), ...others.map(() => false)]);
});

it('gives the outline to the safe answer only', () => {
  const ended: Delivery = { phase: 'ended', commandId: 'cmd', outcome: 'expired' };
  const doubtful: Delivery = { phase: 'accepted', commandId: 'cmd', notice: 'review' };
  show(having(unconfirmed('1'), message('2', doubtful), message('3', ended)));
  const outlined = screen
    .getAllByRole('button')
    .filter((button) => button.classList.contains('button--outline'));
  expect(outlined.map((button) => button.textContent)).toEqual([
    'Try again',
    'Refresh status',
    'Restore to draft',
  ]);
  expect(screen.getAllByRole('button', { name: /Copy message|Dismiss/ })).toHaveLength(6);
});

it('tells a screen reader which message it is about, and why', () => {
  resetAsyncStatusAnnouncements();
  vi.useFakeTimers();
  const reason = 'The Agent can’t take this message.';
  const page = (delivery: Delivery, inBox?: string) => (
    <InputMessages
      box="empty"
      input={{ ...having(message('1', delivery)), inBox }}
      onAction={() => {}}
      find={() => null}
    />
  );
  const heard = (live: 'polite' | 'assertive') =>
    [...document.querySelectorAll(`[data-live-announcer] [aria-live="${live}"] > *`)].map(
      ({ textContent }) => textContent,
    );
  const { rerender } = render(page({ phase: 'sending' }));
  act(() => vi.advanceTimersByTime(100));
  expect(heard('assertive')).toEqual([]);
  rerender(page({ phase: 'refused', reason }));
  act(() => vi.advanceTimersByTime(100));
  // The text goes back into the box, and the line has the focus. Neither says it again.
  rerender(page({ phase: 'refused', reason }, '1'));
  screen.getByRole('article', { name: 'You' }).focus();
  act(() => vi.advanceTimersByTime(100));
  expect(heard('assertive')).toEqual([`Your message “Text of 1”: Not sent. ${reason}`]);
  expect(heard('polite').join()).not.toContain('Not sent');
  resetAsyncStatusAnnouncements();
  vi.useRealTimers();
});
