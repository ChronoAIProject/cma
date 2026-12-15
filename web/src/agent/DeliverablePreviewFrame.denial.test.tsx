import { act, fireEvent, render, screen } from '@testing-library/react';
import { useContext } from 'react';
import { expect, it, vi } from 'vitest';
import { createClient } from '@cma/client';
import { DeliverablePreviewFrame } from './DeliverablePreviewFrame';
import { DeliverablePreviewContext, type DeliverableSelection } from './previewSelection';

const dismissals = vi.hoisted(() => [] as Array<() => void>);
vi.mock('./DeliverablePreview', async () => {
  const { useLayoutEffect } = await import('react');
  return {
    DeliverablePreview: ({ onDenied }: { readonly onDenied: () => void }) => {
      useLayoutEffect(() => {
        dismissals.push(onDenied);
      }, [onDenied]);
      return <aside aria-label="Deliverable preview">Synthetic preview</aside>;
    },
  };
});

it('rejects a late denial for an earlier opening of the same item and restores the current opener', () => {
  const access = {
    agentId: 'agt_fixture',
    viewerId: 'reader',
    client: createClient({ baseUrl: 'https://fixture.invalid' }).agents,
  };
  let selection: DeliverableSelection | undefined;
  function Trigger() {
    const preview = useContext(DeliverablePreviewContext)!;
    return (
      <button
        onClick={(event) => {
          selection ??= {
            access,
            answerId: 'event:3',
            trigger: event.currentTarget,
            item: {
              id: 'delivery_fixture',
              reference: {
                agent_id: access.agentId,
                name: 'notes.txt',
                media_type: 'application/octet-stream',
                size_bytes: 0,
                sha256: 'a'.repeat(64),
                resource: { kind: 'live_file', path: 'notes.txt' },
              },
              status: 'unchecked',
            },
          };
          preview.open(selection);
        }}
      >
        Preview notes
      </button>
    );
  }
  const close = vi.fn();
  render(
    <DeliverablePreviewFrame
      previewScope="reader:fixture"
      onPreviewOpen={vi.fn()}
      onDetailsClose={close}
      detailsOpen={false}
      sidebar={null}
      center={<Trigger />}
    />,
  );
  const opener = screen.getByRole('button', { name: 'Preview notes' });
  fireEvent.click(opener);
  const first = dismissals.at(-1)!;
  fireEvent.click(opener);
  const second = dismissals.at(-1)!;
  expect(second).not.toBe(first);
  act(first);
  expect(screen.getByRole('complementary', { name: 'Deliverable preview' })).toBeInTheDocument();
  expect(close).not.toHaveBeenCalled();
  act(second);
  expect(screen.queryByRole('complementary', { name: 'Deliverable preview' })).toBeNull();
  expect(opener).toHaveFocus();
  expect(close).toHaveBeenCalledOnce();
});
