import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { MessageStream } from './MessageStream';
import { attachmentMarker } from './attachments';
import { conversationFromTranscript } from './conversation';

const timestamp = '2026-11-29T00:00:00Z';
const manifest = JSON.stringify(
  ['notes.txt', 'chart.png'].map((name) => ({
    name,
    path: `/home/attachments/agt_fixture/${name}`,
    media_type: 'application/octet-stream',
    size_bytes: 16,
  })),
);

for (const source of ['sending', 'reloaded'] as const) {
  describe(source, () => {
    it.each([
      [
        'attachment caption',
        `Review the notes.\nThen check the chart.${attachmentMarker}${manifest}`,
        'Review the notes.\nThen check the chart.',
      ],
      [
        'attachments only',
        `Please review the attached files.${attachmentMarker}${manifest}`,
        'notes.txt\nchart.png',
      ],
      ['plain text', 'First line.\nSecond line.', 'First line.\nSecond line.'],
      [
        'plain text matching the fallback prompt',
        'Please review the attached files.',
        'Please review the attached files.',
      ],
      [
        'literal marker',
        `Example${attachmentMarker}{invalid JSON}`,
        `Example${attachmentMarker}{invalid JSON}`,
      ],
    ])('copies %s', async (_, content, expected) => {
      const actor = userEvent.setup();
      const copy = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
      const conversation = conversationFromTranscript({
        agentId: 'agent',
        throughSeq: source === 'sending' ? 0 : 2,
        turns:
          source === 'sending'
            ? []
            : [
                {
                  turnSequence: 1,
                  startedAt: timestamp,
                  ownerMessage: content,
                  agentMessages: [],
                  messages: [{ sequence: 2, role: 'user', content, appendedAt: timestamp }],
                  outcome: { type: 'completed' },
                },
              ],
      });
      render(
        <MessageStream
          conversation={conversation}
          onApproval={vi.fn()}
          sentMessages={
            source === 'sending'
              ? [{ id: 'local', text: content, status: 'Sending…', sending: true }]
              : undefined
          }
        />,
      );
      await actor.click(screen.getByRole('button', { name: 'Copy content' }));
      expect(copy).toHaveBeenCalledExactlyOnceWith(expected);
    });
  });
}
