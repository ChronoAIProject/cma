import { fireEvent, screen } from '@testing-library/react';
import { starterTitle } from '../create/taskTemplateLabels.test-support';

export function selectTaskTemplate(name: string) {
  const expanded = screen.queryByRole('button', { name: starterTitle(name) });
  if (expanded) {
    fireEvent.click(expanded);
    return;
  }
  fireEvent.click(screen.getByRole('button', { name: 'Templates' }));
  fireEvent.click(screen.getByRole('menuitem', { name }));
}
