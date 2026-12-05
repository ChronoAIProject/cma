import { useState } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { CustomSourceFields } from './CustomSourceFields';
import { defaultSource } from './model';

function Draft() {
  const [value, setValue] = useState(() => defaultSource('custom'));
  return <CustomSourceFields value={value} onChange={setValue} />;
}

it('explains a missing slash and clears the error when the attachment path is corrected', () => {
  render(<Draft />);
  fireEvent.click(screen.getByLabelText('Accept event attachments'));
  const path = screen.getByRole('textbox', { name: 'Attachment list path' });

  expect(path).toHaveValue('/attachments');
  fireEvent.change(path, { target: { value: 'nested/files' } });
  fireEvent.blur(path);
  expect(path).toBeInvalid();
  expect(path).toHaveAccessibleDescription(
    'Required. Path inside event data, for example /attachments. Start the attachment list path with /.',
  );

  fireEvent.change(path, { target: { value: '/nested/files' } });
  fireEvent.blur(path);
  expect(path).toBeValid();
  expect(path).toHaveAccessibleDescription(
    'Required. Path inside event data, for example /attachments.',
  );

  fireEvent.change(path, { target: { value: '' } });
  fireEvent.blur(path);
  expect(path).toBeInvalid();
  expect(path).toHaveAttribute('aria-invalid', 'true');
  expect(path).not.toHaveAccessibleDescription(/Start the attachment list path/);
});
