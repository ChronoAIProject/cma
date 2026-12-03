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

it.each(['tab', 'panel input'] as const)(
  'keeps selection and focus together when removal starts on the %s',
  async (focusOwner) => {
    function ChangingTabs({ keys }: { readonly keys: readonly string[] }) {
      const [selected, select] = useState('Beta');
      return (
        <>
          <button type="button">Outside</button>
          <Tabs selected={selected} onSelect={select}>
            <TabList className="views" label="Views">
              {keys.map((key) => (
                <Tab key={key} id={key}>
                  {key}
                </Tab>
              ))}
            </TabList>
            {keys.map((key) => (
              <TabPanel key={key} id={key}>
                <input aria-label={`${key} input`} />
              </TabPanel>
            ))}
          </Tabs>
        </>
      );
    }

    const user = userEvent.setup();
    const view = render(<ChangingTabs keys={['Alpha', 'Beta', 'Gamma']} />);
    await user.tab();
    await user.tab();
    expect(screen.getByRole('tab', { name: 'Beta' })).toHaveFocus();
    if (focusOwner === 'panel input') {
      await user.tab();
      expect(screen.getByRole('textbox', { name: 'Beta input' })).toHaveFocus();
    }
    view.rerender(<ChangingTabs keys={['Alpha', 'Gamma']} />);
    expect(screen.getByRole('tab', { name: 'Gamma', selected: true })).toHaveFocus();
    expect(screen.getByRole('tabpanel', { name: 'Gamma' })).toBeVisible();

    const outside = screen.getByRole('button', { name: 'Outside' });
    await user.click(outside);
    view.rerender(<ChangingTabs keys={['Alpha']} />);
    expect(screen.getByRole('tab', { name: 'Alpha', selected: true })).toBeInTheDocument();
    expect(outside).toHaveFocus();
    view.rerender(<ChangingTabs keys={[]} />);
    expect(screen.queryByRole('tab')).toBeNull();
    expect(outside).toHaveFocus();
  },
);
