import { useRef, useState } from 'react';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { restoreOpenerFocus } from '../ui/focus';
import { HtmlPreview } from './HtmlPreview';

const name = 'weekly-overview-with-a-long-title-for-the-mobile-preview.html';

// A browser preserves WindowProxy identity when the shell URL is assigned.
beforeEach(() =>
  vi.spyOn(HTMLIFrameElement.prototype, 'contentWindow', 'get').mockReturnValue(window),
);
afterEach(() => vi.restoreAllMocks());

function tellRendererResult(kind: string) {
  const iframe = screen.getByTitle<HTMLIFrameElement>(`Static HTML preview of ${name}`);
  const generation = new URL(iframe.src).hash.slice(1);
  act(() => {
    for (const message of ['ready', kind])
      window.dispatchEvent(
        new MessageEvent('message', {
          source: iframe.contentWindow,
          origin: 'null',
          data: [generation, message],
        }),
      );
  });
  return iframe;
}

it('keeps a partly filtered document between its notice and footer', async () => {
  render(
    <HtmlPreview
      name={name}
      source="<p>Report</p>"
      editor={null}
      busy={false}
      onDownload={vi.fn()}
      onClose={vi.fn()}
    />,
  );
  await screen.findByRole('tab', { name: 'Preview' });
  const frame = tellRendererResult('filtered');
  const panel = screen.getByRole('tabpanel', { name: 'Preview' });
  const notice = within(panel).getByText('Some content was removed from this static preview.');
  const footer = within(panel).getByText(/^Static preview/);
  expect(panel).toContainElement(frame);
  expect(notice.compareDocumentPosition(frame)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  expect(frame.compareDocumentPosition(footer)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
});

it('starts a new renderer after Retry in the restored Preview tab', async () => {
  render(
    <HtmlPreview
      name={name}
      source="<p>Report</p>"
      editor={<textarea aria-label="HTML source" defaultValue="<p>Report</p>" />}
      busy={false}
      onDownload={vi.fn()}
      onClose={vi.fn()}
    />,
  );
  const preview = await screen.findByRole('tab', { name: 'Preview' });
  tellRendererResult('failed');
  fireEvent.click(screen.getByRole('tab', { name: 'Code' }));
  expect(await screen.findByRole('textbox', { name: 'HTML source' })).toBeVisible();
  fireEvent.click(preview);

  const failedFrame = tellRendererResult('failed');
  const panel = screen.getByRole('tabpanel', { name: 'Preview' });
  fireEvent.click(within(panel).getByRole('button', { name: 'Retry preview' }));
  const recoveredFrame = tellRendererResult('rendered');
  expect(recoveredFrame.src).not.toBe(failedFrame.src);
  expect(panel).toContainElement(recoveredFrame);
  expect(within(panel).queryByRole('button', { name: 'Retry preview' })).toBeNull();
});

it('takes one renderer Escape per layer and restores each opener', async () => {
  function Deliverable() {
    const [open, setOpen] = useState(true);
    const opener = useRef<HTMLButtonElement>(null);
    return (
      <>
        <button ref={opener}>Preview report</button>
        {open && (
          <HtmlPreview
            name={name}
            source="<p>Report</p>"
            editor={null}
            busy={false}
            onDownload={vi.fn()}
            onClose={() => {
              setOpen(false);
              restoreOpenerFocus(opener.current);
            }}
          />
        )}
      </>
    );
  }
  render(<Deliverable />);
  fireEvent.click(await screen.findByRole('button', { name: 'Expand preview' }));
  const expanded = await screen.findByRole('dialog', { name });
  await within(expanded).findByRole('tab', { name: 'Preview' });
  tellRendererResult('escape');
  await waitFor(() => expect(expanded).not.toBeInTheDocument());
  expect(await screen.findByRole('button', { name: 'Expand preview' })).toHaveFocus();

  tellRendererResult('escape');
  expect(screen.queryByRole('button', { name: 'Expand preview' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Preview report' })).toHaveFocus();
});

it('restores focus to the expand button while the preview content is rechecked', async () => {
  const source = '<p>Report</p>';
  const preview = (content: string | undefined) => (
    <HtmlPreview
      name={name}
      source={content}
      busy={false}
      onDownload={vi.fn()}
      onClose={vi.fn()}
    />
  );
  const { rerender } = render(preview(source));
  fireEvent.click(await screen.findByRole('button', { name: 'Expand preview' }));
  const dialog = await screen.findByRole('dialog', { name });
  await within(dialog).findByRole('tab', { name: 'Preview' });

  act(() => {
    tellRendererResult('escape');
    rerender(preview(undefined));
  });

  const expand = await screen.findByRole('button', { name: 'Expand preview' });
  await waitFor(() => expect(expand).toHaveFocus());
  expect(expand).toHaveAttribute('aria-disabled', 'true');
  fireEvent.click(expand);
  expect(screen.queryByRole('dialog', { name })).toBeNull();

  rerender(preview(source));
  expect(expand).toHaveFocus();
  expect(expand).not.toHaveAttribute('aria-disabled');
  fireEvent.click(expand);
  expect(await screen.findByRole('dialog', { name })).toBeVisible();
});
