import styles from './catalogue.module.css';
import { useEffect, useRef, useState } from 'react';
import { Button } from '../ui/Button';
import { Menu, type MenuEntry } from '../ui/Menu';
import { MoreActions } from '../ui/MoreActions';
import { Modal } from '../ui/Modal';
import { Popover } from '../ui/Popover';
import { RiskConfirmation } from '../ui/RiskConfirmation';
import { Tooltip } from '../ui/Tooltip';
import { PlateScrim, usePlateFocus } from '../ui/plate';
import { Sample, type Example } from './example';

const menuItems: readonly MenuEntry[] = [
  { type: 'label', id: 'heading', text: 'Sample actions' },
  { id: 'rename', label: 'Rename' },
  { id: 'publish', label: 'Publish', disabled: true, reason: 'Draft is incomplete' },
  { type: 'separator', id: 'divider' },
  { id: 'remove', label: 'Remove', danger: true },
];

function MenuExample({ withChoices = false }: { readonly withChoices?: boolean }) {
  const [open, setOpen] = useState(false);
  const [selection, setSelection] = useState('rename');
  const pendingOpen = useRef<number | undefined>(undefined);
  const close = () => setOpen(false);
  const cancelPendingOpen = () => {
    if (pendingOpen.current !== undefined) cancelAnimationFrame(pendingOpen.current);
    pendingOpen.current = undefined;
  };
  useEffect(() => cancelPendingOpen, []);
  const items: readonly MenuEntry[] = withChoices
    ? [
        ...menuItems,
        {
          type: 'choices',
          id: 'direction',
          text: 'Direction',
          selectedId: selection === 'down' ? 'down' : 'up',
          choices: [
            { id: 'up', label: 'Up' },
            { id: 'down', label: 'Down' },
          ],
        },
      ]
    : menuItems;
  return (
    <Sample
      state={
        withChoices
          ? 'Label, selected, disabled, separator, destructive, and choices'
          : 'Closed, open, selected, and disabled rows'
      }
    >
      <Menu
        open={open}
        items={items}
        selectedId={selection}
        label={withChoices ? 'Example menu rows' : 'Example menu'}
        onClose={close}
        onSelect={(id) => {
          setSelection(id);
          close();
        }}
        anchor={
          <Button
            aria-haspopup="menu"
            aria-expanded={open}
            onBlur={cancelPendingOpen}
            onKeyDown={(event) => {
              if (event.key === 'Escape') cancelPendingOpen();
            }}
            onClick={(event) => {
              cancelPendingOpen();
              const trigger = event.currentTarget;
              if (open || event.detail !== 0 || trigger.ownerDocument.activeElement !== trigger) {
                setOpen(!open);
                return;
              }
              // Complete focus scrolling before the menu starts tracking ancestor scrolls.
              trigger.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' });
              pendingOpen.current = requestAnimationFrame(() => {
                pendingOpen.current = requestAnimationFrame(() => {
                  pendingOpen.current = undefined;
                  if (trigger.ownerDocument.activeElement === trigger) setOpen(true);
                });
              });
            }}
          >
            {withChoices ? 'Open menu rows' : 'Open menu'}
          </Button>
        }
      />
    </Sample>
  );
}

function MoreActionsExample() {
  const [selection, setSelection] = useState('');
  return (
    <Sample state="Closed and open">
      <MoreActions items={menuItems} onSelect={setSelection} />
      {selection && <p>Selected {selection}.</p>}
    </Sample>
  );
}

function PopoverExample() {
  const [open, setOpen] = useState(false);
  return (
    <Sample state="Closed and open">
      <Popover
        open={open}
        label="Example popover"
        onClose={() => setOpen(false)}
        anchor={(trigger) => (
          <Button {...trigger} onClick={() => setOpen(!open)}>
            Toggle popover
          </Button>
        )}
      >
        <Button onClick={() => setOpen(false)}>Done</Button>
      </Popover>
    </Sample>
  );
}

function ModalExample() {
  const [mode, setMode] = useState<
    'closed' | 'default' | 'repository' | 'task' | 'headless' | 'locked'
  >('closed');
  const close = () => setMode('closed');
  return (
    <Sample state="Closed, open, presentation, and locked">
      <Button aria-haspopup="dialog" onClick={() => setMode('default')}>
        Open dialog
      </Button>
      <Button aria-haspopup="dialog" onClick={() => setMode('repository')}>
        Open repository dialog
      </Button>
      <Button aria-haspopup="dialog" onClick={() => setMode('task')}>
        Open task dialog
      </Button>
      <Button aria-haspopup="dialog" onClick={() => setMode('headless')}>
        Open headless dialog
      </Button>
      <Button aria-haspopup="dialog" onClick={() => setMode('locked')}>
        Open locked dialog
      </Button>
      <Modal
        open={mode !== 'closed'}
        onClose={close}
        title="Example dialog"
        description="Edit a sample item."
        presentation={mode === 'repository' || mode === 'task' ? mode : undefined}
        headless={mode === 'headless'}
        dismissible={mode !== 'locked'}
        footer={
          <Button variant="primary" onClick={close}>
            Done
          </Button>
        }
      >
        {mode === 'headless' ? <Button onClick={close}>Done</Button> : <p>Edit the sample item.</p>}
      </Modal>
    </Sample>
  );
}

function RiskExample() {
  const [mode, setMode] = useState<
    'closed' | 'default' | 'keep' | 'unavailable' | 'loading' | 'error'
  >('closed');
  const close = () => setMode('closed');
  return (
    <Sample state="Confirmation, emphasized cancel, unavailable, loading, and error">
      <Button aria-haspopup="dialog" onClick={() => setMode('default')}>
        Open confirmation
      </Button>
      <Button aria-haspopup="dialog" onClick={() => setMode('keep')}>
        Emphasize keeping
      </Button>
      <Button aria-haspopup="dialog" onClick={() => setMode('unavailable')}>
        Show unavailable
      </Button>
      <Button aria-haspopup="dialog" onClick={() => setMode('loading')}>
        Show loading
      </Button>
      <Button aria-haspopup="dialog" onClick={() => setMode('error')}>
        Show error
      </Button>
      <RiskConfirmation
        open={mode !== 'closed'}
        title="Remove sample item"
        description="The sample item will be removed."
        acknowledgeLabel="I understand the sample item will be removed."
        confirmLabel="Remove"
        onCancel={close}
        onConfirm={close}
        actionEmphasis={mode === 'keep' ? 'cancel' : undefined}
        confirmDisabled={mode === 'unavailable'}
        busy={mode === 'loading'}
        status={mode === 'loading' ? 'Removing sample item…' : undefined}
        failure={mode === 'error' ? 'The sample item could not be removed.' : undefined}
      />
    </Sample>
  );
}

function ScrimExample() {
  const [open, setOpen] = useState(false);
  const close = () => setOpen(false);
  const panel = useRef<HTMLDivElement>(null);
  usePlateFocus(panel, close, open);
  return (
    <Sample state="Hidden and visible">
      <Button onClick={() => setOpen(!open)} aria-expanded={open}>
        Toggle scrim
      </Button>
      {open && (
        <PlateScrim onClose={close} className={styles['catalogue-dialog-scrim']}>
          <div ref={panel} role="dialog" aria-modal="true" aria-label="Example scrim">
            <Button onClick={close}>Dismiss scrim</Button>
          </div>
        </PlateScrim>
      )}
    </Sample>
  );
}

export const overlayExamples: readonly Example[] = [
  {
    name: 'Menu',
    render: () => (
      <>
        <MenuExample />
        <MenuExample withChoices />
      </>
    ),
  },
  { name: 'MoreActions', render: MoreActionsExample },
  { name: 'Popover', render: PopoverExample },
  { name: 'Modal', render: ModalExample },
  { name: 'RiskConfirmation', render: RiskExample },
  { name: 'PlateScrim', render: ScrimExample },
  {
    name: 'Tooltip',
    render: () => (
      <Sample state="Show on focus or hover">
        <Tooltip
          className={styles['catalogue-tooltip']!}
          trigger={<Button variant="outline">Sharing details</Button>}
        >
          Only people with access can open this item.
        </Tooltip>
      </Sample>
    ),
  },
];
