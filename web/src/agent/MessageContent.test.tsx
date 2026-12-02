import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { MessageContent } from './MessageContent';

afterEach(() => vi.restoreAllMocks());

it('renders GFM structure without activating unsafe links', () => {
  render(
    <MessageContent
      content={`## Result

- [x] Checked
- Uses \`npm test\`

| Gate | Result |
| --- | --- |
| Tests | Pass |

[Report](https://example.test/report) [Unsafe](javascript:alert(1))`}
    />,
  );

  expect(screen.getByRole('heading', { name: 'Result', level: 3 })).toBeInTheDocument();
  expect(screen.getByRole('checkbox')).toBeChecked();
  expect(screen.getByRole('cell', { name: 'Pass' })).toBeInTheDocument();
  expect(screen.getByRole('link', { name: 'Report' })).toHaveAttribute(
    'href',
    'https://example.test/report',
  );
  expect(screen.queryByRole('link', { name: 'Unsafe' })).not.toBeInTheDocument();
  expect(screen.getByText('Unsafe')).toBeInTheDocument();
});

it.each([
  'http://localhost:8080/',
  'http://preview.LOCALHOST.:8080/',
  'http://preview:8080/',
  'http://preview.internal:8080/',
  'http://preview.local:8080/',
  'http://127.1:8080/',
  'http://0.0.0.0:8080/',
  'http://10.0.0.1:8080/',
  'http://100.64.0.1:8080/',
  'http://172.31.0.1:8080/',
  'http://192.168.1.1:8080/',
  'http://169.254.1.1:8080/',
])('renders a Sandbox-local destination as plain text (%s)', (url) => {
  render(
    <MessageContent
      content={`[Preview the page](${url}) · [Report](https://example.test/report)`}
    />,
  );

  expect(screen.queryByRole('link', { name: 'Preview the page' })).not.toBeInTheDocument();
  expect(screen.getByRole('group', { name: 'Preview the page' })).toBeVisible();
  expect(screen.getByText('This address works only inside the Sandbox.')).toBeVisible();
  expect(screen.getByRole('link', { name: 'Report' })).toHaveAttribute(
    'href',
    'https://example.test/report',
  );
});

it('keeps a bare Sandbox-local URL visible without making it clickable', () => {
  const url = 'http://localhost:8080/index.html';
  render(<MessageContent content={`Preview at ${url}`} />);

  expect(screen.queryByRole('link')).not.toBeInTheDocument();
  expect(screen.getByRole('group', { name: url })).toBeVisible();
});

it('lets keyboard users focus a Sandbox-local destination and read why it is local', async () => {
  const user = userEvent.setup();
  render(
    <MessageContent
      content={'[Preview the page](http://localhost:8080/) [Reference](https://example.test/)'}
    />,
  );

  await user.tab();
  expect(document.activeElement).toHaveTextContent('Preview the page');
  const preview = screen.getByRole('group', { name: 'Preview the page' });
  expect(preview).toHaveFocus();
  expect(preview).toHaveAccessibleDescription('This address works only inside the Sandbox.');
  await user.keyboard('{Enter}');
  expect(preview).toHaveFocus();
  expect(screen.queryByRole('link', { name: 'Preview the page' })).not.toBeInTheDocument();
  await user.tab();
  expect(screen.getByRole('link', { name: 'Reference' })).toHaveFocus();
});

it('renders a Sandbox-local media link as text with a streaming caret', () => {
  const { container } = render(
    <MessageContent content="[Clip](http://localhost:8080/clip.mp4)" streaming />,
  );

  expect(screen.getByRole('group', { name: 'Clip' })).toBeVisible();
  expect(container.querySelector('a, video')).toBeNull();
  expect(container.querySelector('[data-streaming-caret]')).toBeInTheDocument();
});

it.each(['https://localhost.example.test/', 'http://192.0.2.1/'])(
  'keeps ordinary browser destinations clickable (%s)',
  (url) => {
    render(<MessageContent content={`[Reference](${url})`} />);
    expect(screen.getByRole('link', { name: 'Reference' })).toHaveAttribute('href', url);
  },
);

it('keeps native command placeholders visible while streaming and after completion', () => {
  const { container, rerender } = render(
    <MessageContent content="Use /goal <objective> to set a goal." streaming />,
  );
  expect(screen.getByText('Use /goal <objective> to set a goal.')).toBeVisible();
  expect(container.querySelector('.agent-content')).toHaveAttribute('data-streaming');
  rerender(
    <MessageContent
      content={'Use /goal <objective> to set a goal.\n\n**Example:** `/goal Fix the tests`'}
    />,
  );
  expect(screen.getByText('Use /goal <objective> to set a goal.')).toBeVisible();
  expect(container.querySelector('objective')).toBeNull();
  expect(container.querySelector('strong')).toHaveTextContent('Example:');
  expect(container.querySelector('code')).toHaveTextContent('/goal Fix the tests');
  expect(container.querySelector('.agent-content')).not.toHaveAttribute('data-streaming');
});

it.each([false, true])(
  'renders hostile raw markup as inert text and blocks unsafe Markdown URLs (streaming=%s)',
  (streaming) => {
    const alert = vi.spyOn(window, 'alert').mockImplementation(() => {});
    const script = '<script>window.alert("script")</script>';
    const image = '<img src="https://example.test/tracker" onerror="window.alert(1)">';
    const rawLink = '<a href="javascript:window.alert(2)">raw link</a>';
    const { container } = render(
      <MessageContent
        streaming={streaming}
        content={`${script}\n\n${image}\n\n${rawLink}\n\n[Unsafe link](javascript:alert(3))\n\n![Unsafe image](data:image/svg+xml;base64,PHN2Zz4=)`}
      />,
    );
    expect(container).toHaveTextContent(script);
    expect(container).toHaveTextContent(image);
    expect(container).toHaveTextContent(rawLink);
    expect(container.querySelector('script,img,svg,iframe,a,[onerror],[onclick]')).toBeNull();
    expect(screen.getByText('Unsafe link')).toBeVisible();
    expect(screen.getByText('Unsafe image')).toBeVisible();
    expect(alert).not.toHaveBeenCalled();
  },
);

it('opens same-origin document links within the SPA and keeps their fragment authority', () => {
  const id = `doc_${'a'.repeat(32)}`;
  const token = 'b'.repeat(64);
  const changed = vi.fn((event: Event) => event.preventDefault());
  const push = vi.spyOn(window.history, 'pushState');
  window.addEventListener('cma:route-request', changed);
  render(<MessageContent content={`[Document](/artifacts/${id}#token=${token})`} />);
  screen.getByRole('link', { name: 'Document' }).click();
  expect(push).not.toHaveBeenCalled();
  expect(changed).toHaveBeenCalledOnce();
  expect((changed.mock.calls[0]![0] as CustomEvent<string>).detail).toBe(
    `/artifacts/${id}#token=${token}`,
  );
  window.removeEventListener('cma:route-request', changed);
});
