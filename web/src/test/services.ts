import { fireEvent, screen, within } from '@testing-library/react';

export function chooseService(name: 'Agent Manager' | 'Event Gateway') {
  const services = screen.getByRole('navigation', { name: 'Services' });
  fireEvent.click(within(services).getByRole('link', { name }));
}
