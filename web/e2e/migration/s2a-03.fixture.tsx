import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import { Menu } from '../../src/ui/Menu';
import { Modal } from '../../src/ui/Modal';
import { Popover } from '../../src/ui/Popover';
import '../../src/styles/tokens.css';

function Fixture() {
  const [modal, setModal] = useState(false);
  const [card, setCard] = useState(false);
  const [menu, setMenu] = useState(false);
  const closeCard = () => {
    setMenu(false);
    setCard(false);
  };

  return (
    <>
      <button type="button" onClick={() => setModal(true)}>
        Open dialog
      </button>
      <Modal open={modal} title="Settings" onClose={() => setModal(false)}>
        <button type="button" style={{ display: 'block' }}>
          Outside card
        </button>
        <Popover
          open={card}
          label="Controls"
          side="bottom"
          align="start"
          onClose={closeCard}
          anchor={
            <button
              type="button"
              aria-haspopup="dialog"
              aria-expanded={card}
              onClick={() => setCard(!card)}
            >
              Open card
            </button>
          }
        >
          <button type="button">First control</button>
          <Menu
            open={menu}
            label="Options"
            items={[{ id: 'one', label: 'First option' }]}
            onClose={() => setMenu(false)}
            onSelect={() => setMenu(false)}
            anchor={
              <button type="button" aria-expanded={menu} onClick={() => setMenu(!menu)}>
                Open menu
              </button>
            }
          />
        </Popover>
      </Modal>
    </>
  );
}

const root = document.getElementById('root');
if (root === null) throw new Error('Missing Popover fixture root');
createRoot(root).render(<Fixture />);
