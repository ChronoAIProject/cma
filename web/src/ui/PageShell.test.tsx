import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { Button } from './Button';
import { Card } from './Card';
import { EmptyState } from './EmptyState';
import { ListRow } from './ListRow';
import { PageShell } from './PageShell';
import { Section } from './Section';

it('gives each section a heading and keeps the action separate from row navigation', async () => {
  const actor = userEvent.setup();
  const details = vi.fn();
  const surface = (hasTasks: boolean) => (
    <main>
      <PageShell title="Environment" actions={<Button>New task</Button>}>
        <Section title="Tasks">
          <Card layout="list">
            {hasTasks ? (
              <ListRow
                title="Review notes"
                description="Finished"
                href="#notes"
                current
                trailing={<Button onClick={details}>Details</Button>}
              />
            ) : (
              <EmptyState title="No tasks yet" />
            )}
          </Card>
        </Section>
      </PageShell>
    </main>
  );

  const { rerender } = render(surface(true));
  const heading = screen.getByRole('heading', { level: 1, name: 'Environment' });
  const tasks = screen.getByRole('region', { name: 'Tasks' });
  const link = within(tasks).getByRole('link', { name: 'Review notes' });
  const button = within(tasks).getByRole('button', { name: 'Details' });
  expect(link).toHaveAccessibleDescription('Finished');
  expect(link).toHaveAttribute('aria-current', 'page');
  expect(link).not.toContainElement(button);
  await actor.click(button);
  expect(details).toHaveBeenCalledOnce();
  rerender(surface(false));
  expect(heading).toBe(screen.getByRole('heading', { level: 1 }));
  expect(within(tasks).getByText('No tasks yet')).toBeVisible();
});
