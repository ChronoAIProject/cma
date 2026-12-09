import { render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import RichDocumentEditor from './RichDocumentEditor';

it('preserves checkbox states and the editor instance when switching between Preview and Edit', () => {
  const props = {
    source: '- [ ] Draft\n- [x] Published',
    onChange: vi.fn(),
    onSave: vi.fn(),
  };
  const { rerender } = render(<RichDocumentEditor {...props} editable={false} />);
  const editor = screen.getByRole('textbox', { name: 'Document content' });
  const [draft, published] = screen.getAllByRole('checkbox');
  expect(draft).toHaveAccessibleName(/Draft/);
  expect(published).toHaveAccessibleName(/Published/);

  for (const editable of [false, true, false, true]) {
    rerender(<RichDocumentEditor {...props} editable={editable} />);
    expect(screen.getByRole('textbox', { name: 'Document content' })).toBe(editor);
    expect(screen.getAllByRole('checkbox')[0]).toBe(draft);
    expect(screen.getAllByRole('checkbox')[1]).toBe(published);
    expect(draft).not.toBeChecked();
    expect(published).toBeChecked();
    if (editable) {
      expect(draft).toBeEnabled();
      expect(published).toBeEnabled();
    } else {
      expect(draft).toBeDisabled();
      expect(published).toBeDisabled();
    }
  }
  expect(props.onChange).not.toHaveBeenCalled();
});
