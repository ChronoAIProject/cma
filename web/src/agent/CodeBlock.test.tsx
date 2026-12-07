import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { MessageContent } from './MessageContent';

const { announcement } = vi.hoisted(() => ({ announcement: vi.fn() }));
vi.mock('@react-aria/live-announcer', () => ({ announce: announcement }));

afterEach(() => {
  announcement.mockClear();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

function clipboard(writeText: (text: string) => Promise<void>) {
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
}

describe('CodeBlock', () => {
  it('labels a fenced block with its info string and copies the code exactly', async () => {
    const user = userEvent.setup();
    const writeText = vi.fn(() => Promise.resolve());
    clipboard(writeText);
    const { container } = render(<MessageContent content={'```bash\nnpm run build\n```'} />);
    expect(container.querySelector('.code-block__language')).toHaveTextContent('bash');
    await user.click(screen.getByRole('button', { name: 'Copy code' }));
    expect(writeText).toHaveBeenCalledWith('npm run build');
    expect(await screen.findByText('Code copied')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Copy code' })).toHaveAttribute('title', 'Copied');
  });

  it('numbers explicit diff hunks and copies the source without the gutter', async () => {
    const user = userEvent.setup();
    const writeText = vi.fn(() => Promise.resolve());
    clipboard(writeText);
    const diff = [
      '--- a/example',
      '+++ b/example',
      '@@ -3,2 +7,2 @@',
      '-old',
      '+new',
      ' same',
      '@@ -10,0 +18 @@',
      '+added',
    ].join('\n');
    const { container } = render(<MessageContent content={['```diff', diff, '```'].join('\n')} />);
    expect(container.querySelector('pre code')?.textContent).toBe(diff);
    expect(
      Array.from(container.querySelectorAll('.code-block__line-number[data-line]')).map((line) =>
        line.getAttribute('data-line'),
      ),
    ).toEqual(['3', '7', '8', '18']);
    expect(container.querySelector('[data-kind=removed]')).toHaveTextContent('-old');
    expect(container.querySelectorAll('[data-kind=added]')).toHaveLength(2);
    await user.click(screen.getByRole('button', { name: 'Copy code' }));
    expect(writeText).toHaveBeenCalledExactlyOnceWith(diff);
  });

  it('returns to Copy after a moment', async () => {
    clipboard(() => Promise.resolve());
    render(<MessageContent content={'```\nls\n```'} />);
    vi.useFakeTimers();
    await act(async () => {
      screen.getByRole('button', { name: 'Copy code' }).click();
      await Promise.resolve();
    });
    expect(screen.getByText('Code copied')).toBeInTheDocument();
    act(() => vi.advanceTimersByTime(2000));
    expect(screen.queryByText('Code copied')).not.toBeInTheDocument();
  });

  it('draws no language label for a fence without an info string', () => {
    const { container } = render(<MessageContent content={'```\nplain\n```'} />);
    expect(container.querySelector('.code-block__language')).toBeNull();
    expect(container.querySelector('pre')).toHaveTextContent('plain');
  });

  it('announces a failed copy and clears it after retrying the full block', async () => {
    const user = userEvent.setup();
    const code = 'console.log(1);\n  console.log(2);';
    const writeText = vi
      .fn()
      .mockRejectedValueOnce(new Error('denied'))
      .mockResolvedValueOnce(undefined);
    clipboard(writeText);
    render(<MessageContent content={['```js', code, '```'].join('\n')} />);

    const button = screen.getByRole('button', { name: 'Copy code' });
    await user.click(button);
    const failure = 'Copy failed. Select and copy the code above.';
    const message = await screen.findByText(failure);
    expect(message).toBeVisible();
    await waitFor(() => expect(announcement).toHaveBeenCalledWith(failure, 'assertive'));
    expect(button).toBeEnabled();
    await user.click(button);
    expect(await screen.findByText('Code copied')).toBeVisible();
    await waitFor(() => expect(announcement).toHaveBeenCalledWith('Code copied', 'polite'));
    expect(writeText.mock.calls).toEqual([[code], [code]]);
  });

  it('reports a missing clipboard as a failed copy', async () => {
    const user = userEvent.setup();
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined });
    render(<MessageContent content={'```\nls\n```'} />);
    await user.click(screen.getByRole('button', { name: 'Copy code' }));
    const failure = 'Copy failed. Select and copy the code above.';
    const message = await screen.findByText(failure);
    expect(message).toBeVisible();
    await waitFor(() => expect(announcement).toHaveBeenCalledWith(failure, 'assertive'));
  });

  it('holds Copy while the reply is still streaming', () => {
    render(<MessageContent content={'```sh\nrm -rf bu'} streaming />);
    const key = screen.getByRole('button', { name: 'Copy code' });
    expect(key).toBeDisabled();
    expect(key).toHaveAttribute('title', 'Available when the reply finishes');
  });
});
