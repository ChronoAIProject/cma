import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { expect, it } from 'vitest';
import { Tab, TabList, TabPanel, Tabs } from './Tabs';

function Views({ available }: { readonly available: boolean }) {
  const [selected, select] = useState('first');
  return (
    <Tabs
      selected={selected === 'last' && !available ? 'first' : selected}
      onSelect={select}
      activation="manual"
    >
      <TabList className="views" label="Views">
        <Tab id="first">First</Tab>
        <Tab id="disabled" isDisabled>
          Unavailable
        </Tab>
        {available && <Tab id="last">Last</Tab>}
      </TabList>
      <TabPanel id="first">First content</TabPanel>
      {available && <TabPanel id="last">Last content</TabPanel>}
    </Tabs>
  );
}

it('moves focus without activating in manual mode, skips disabled tabs, and adapts to removal', async () => {
  const user = userEvent.setup();
  const view = render(<Views available />);
  const first = screen.getByRole('tab', { name: 'First' });
  const unavailable = screen.getByRole('tab', { name: 'Unavailable' });
  const last = screen.getByRole('tab', { name: 'Last' });
  await user.tab();
  expect(first).toHaveFocus();
  expect(unavailable).toBeDisabled();
  await user.keyboard('{ArrowRight}');
  expect(last).toHaveFocus();
  expect(first).toHaveAttribute('aria-selected', 'true');
  expect(screen.getByRole('tabpanel', { name: 'First' })).toBeVisible();
  await user.keyboard('{Enter}');
  expect(last).toHaveAttribute('aria-selected', 'true');
  expect(screen.getByRole('tabpanel', { name: 'Last' })).toBeVisible();

  view.rerender(<Views available={false} />);
  expect(first).toHaveAttribute('aria-selected', 'true');
  expect(screen.getByRole('tabpanel', { name: 'First' })).toBeVisible();
  expect(screen.queryByRole('tab', { name: 'Last' })).toBeNull();
});

it('relinks a panel rendered for the current selection after switching tabs', async () => {
  function CurrentPanel() {
    const [selected, select] = useState('first');
    return (
      <Tabs selected={selected} onSelect={select}>
        <TabList className="views" label="Views">
          <Tab id="first">First</Tab>
          <Tab id="last">Last</Tab>
        </TabList>
        <TabPanel id={selected}>{selected} content</TabPanel>
      </Tabs>
    );
  }

  const user = userEvent.setup();
  render(<CurrentPanel />);
  await user.tab();
  for (const name of ['Last', 'First']) {
    await user.keyboard('{ArrowRight}');
    const tab = screen.getByRole('tab', { name, selected: true });
    const panel = screen.getByRole('tabpanel', { name });
    expect(tab).toHaveAttribute('aria-controls', panel.id);
    expect(panel).toHaveAttribute('aria-labelledby', tab.id);
  }
});
