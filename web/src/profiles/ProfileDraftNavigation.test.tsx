import { render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import * as shared from '../ui/forms/useUnsavedFormNavigation';
import { ProfileDraftNavigation } from './ProfileDraftNavigation';

it('uses the shared guard with the profile prompt copy', () => {
  const guard = vi.spyOn(shared, 'useUnsavedFormNavigation').mockReturnValue({
    release: vi.fn(),
    navigationPrompt: <p>Shared confirmation</p>,
  });
  try {
    render(<ProfileDraftNavigation dirty description="Your profile has unsaved changes." />);
    expect(guard).toHaveBeenCalledWith(true, {
      title: 'Leave without saving?',
      description: 'Your profile has unsaved changes.',
      leaveLabel: 'Leave without saving',
    });
    expect(screen.getByText('Shared confirmation')).toBeInTheDocument();
  } finally {
    guard.mockRestore();
  }
});
