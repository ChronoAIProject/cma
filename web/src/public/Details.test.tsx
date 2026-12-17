import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { PUBLIC_PREVIEW } from '../test/public';
import { Details } from './Details';

it.each([undefined, false, true])(
  'describes the shared desktop only when included (%s)',
  (machine_included) => {
    const preview = {
      ...PUBLIC_PREVIEW,
      technical: { ...PUBLIC_PREVIEW.technical, machine_included },
    };
    render(<Details preview={preview} expanded />);
    if (machine_included) {
      expect(screen.getByText('Computer').nextElementSibling).toHaveTextContent('Shared desktop');
    } else {
      expect(screen.queryByText('Shared desktop')).not.toBeInTheDocument();
    }
  },
);

it.each(['', '   ', '\n\t\r\n'])('omits an empty first message (%j)', (first_message) => {
  const { container } = render(<Details preview={{ ...PUBLIC_PREVIEW, first_message }} />);
  fireEvent.click(screen.getByText('Technical details', { selector: 'summary' }));

  expect(screen.getByText('Services')).toBeVisible();
  expect(screen.queryByRole('heading', { name: 'Your first message' })).not.toBeInTheDocument();
  expect(container.querySelector('pre')).not.toBeInTheDocument();
});

it('keeps the exact formatting of a nonempty first message', () => {
  const first_message = '  Inspect this project.\n\tKeep my formatting.  \n';
  const { container } = render(<Details preview={{ ...PUBLIC_PREVIEW, first_message }} expanded />);

  expect(screen.getByRole('heading', { name: 'Your first message' })).toBeVisible();
  expect(container.querySelector('pre')?.textContent).toBe(first_message);
});
