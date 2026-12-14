import { useState } from 'react';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { ChannelPolicyFields } from './studio.test-support';
import type { Fields } from './model';

function ReplyDraft() {
  const [value, setValue] = useState<Fields>({
    sources: [{ type: 'custom' }],
    reply: { sinks: [{ type: 'source' }] },
  });
  return <ChannelPolicyFields value={value} onChange={setValue} part="policy" />;
}

it.each(['keyboard', 'pointer'] as const)(
  'keeps focus in reply destinations after trailing removals with the %s',
  async (input) => {
    const user = userEvent.setup();
    render(<ReplyDraft />);
    const add = screen.getByRole('button', { name: 'Add reply destination' });
    await user.click(add);
    await user.click(add);
    expect(add).toBeDisabled();
    for (const [index, type] of [
      'Original conversation',
      'Synchronous response',
      'Result webhook',
    ].entries()) {
      expect(
        screen.getByLabelText(`Destination ${index + 1} type`, { selector: 'button' }),
      ).toHaveAccessibleName(`${type} Destination ${index + 1} type`);
    }

    for (const index of [3, 2, 1]) {
      const remove = screen.getByRole('button', { name: `Remove destination ${index}` });
      if (input === 'keyboard') {
        remove.focus();
        await user.keyboard('{Enter}');
      } else {
        await user.click(remove);
      }
      expect(
        screen.queryByRole('group', { name: `Reply destination ${index}` }),
      ).not.toBeInTheDocument();
      expect(add).toBeEnabled();
      const target =
        index > 1 ? screen.getByRole('button', { name: `Remove destination ${index - 1}` }) : add;
      expect(target).toHaveFocus();
      if (index > 1) {
        await user.tab();
        expect(add).toHaveFocus();
      }
    }
  },
);
