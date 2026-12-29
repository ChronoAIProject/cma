import '../../src/styles/app.css';
import { useState, type CSSProperties } from 'react';
import { createRoot } from 'react-dom/client';
import { Button } from '../../src/ui/Button';
import { Menu, type MenuEntry } from '../../src/ui/Menu';
import '../../src/styles/design-platform.css';
import '../../src/styles/effects-typography.css';
import '../../src/styles/tokens.css';

const params = new URLSearchParams(window.location.search);
const edge = params.get('edge');
document.body.toggleAttribute('data-ds-dark-theme', params.get('theme') === 'dark');
const anchorPlacement: CSSProperties =
  edge === 'bottom' || edge === 'corner'
    ? {
        position: 'fixed',
        bottom: 12,
        left: edge === 'corner' ? undefined : '30%',
        right: edge === 'corner' ? 12 : undefined,
      }
    : edge === 'right'
      ? { position: 'fixed', top: 120, right: 12 }
      : { position: 'fixed', top: 120, left: 20 };

function RichLabel() {
  const [label, setLabel] = useState('Zebra');
  return (
    <span onMouseEnter={() => setLabel('Yak')}>
      {label} <small>workspace</small>
    </span>
  );
}

function Fixture() {
  const [open, setOpen] = useState(false);
  const [selected, setSelected] = useState('');
  const entries: readonly MenuEntry[] = [
    { id: 'alpha', label: 'Alpha' },
    { id: 'beta', label: 'Beta' },
    { id: 'rich', label: <RichLabel /> },
    ...Array.from({ length: 5 }, (_, index) => ({
      id: `action-${index}`,
      label: `Action ${index + 1}`,
    })),
  ];

  return (
    <div style={{ height: '200vh' }}>
      <div style={anchorPlacement}>
        <Menu
          open={open}
          label="Actions"
          side={edge === 'right' || edge === 'corner' ? 'right' : 'bottom'}
          items={entries}
          onClose={() => setOpen(false)}
          onSelect={(id) => {
            setSelected(id);
            setOpen(false);
          }}
          anchor={
            <Button
              type="button"
              aria-haspopup="menu"
              aria-expanded={open}
              onClick={() => setOpen(!open)}
            >
              Open actions
            </Button>
          }
        />
      </div>
      <button type="button" style={{ position: 'fixed', top: 65, left: 20 }}>
        <span>Outside</span>
      </button>
      <p style={{ position: 'fixed', top: 0, left: 20 }}>Page content</p>
      <output aria-label="Selected action">{selected}</output>
    </div>
  );
}

const root = document.getElementById('root');
if (!root) throw new Error('Missing Menu fixture root');
createRoot(root).render(<Fixture />);
