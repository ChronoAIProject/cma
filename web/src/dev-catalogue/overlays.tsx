import { useEffect, useRef, useState, type ComponentProps } from 'react';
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

function CatalogueMenu({
  trigger,
  onSelect,
  ...menu
}: Omit<ComponentProps<typeof Menu>, 'anchor' | 'open' | 'onClose' | 'returnFocusRef'> & {
  readonly trigger: string;
}) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLButtonElement>(null);
  const opening = useRef<number | undefined>(undefined);

  function cancelOpening() {
    if (opening.current === undefined) return;
    cancelAnimationFrame(opening.current);
    opening.current = undefined;
  }
  useEffect(() => cancelOpening, []);

  return (
    <Menu
      {...menu}
      open={open}
      onClose={() => setOpen(false)}
      onSelect={(id) => {
        onSelect(id);
        setOpen(false);
      }}
      returnFocusRef={anchor}
      anchor={
        <Button
          ref={anchor}
          aria-haspopup="menu"
          aria-expanded={open}
          onBlur={cancelOpening}
          onKeyDown={(event) => {
            if (event.key === 'Escape') cancelOpening();
          }}
          onClick={(event) => {
            if (open || opening.current !== undefined) {
              cancelOpening();
              setOpen(false);
              return;
            }
            if (event.detail !== 0) {
              setOpen(true);
              return;
            }
            const button = event.currentTarget;
            button.scrollIntoView({ block: 'nearest', behavior: 'instant' });
            // A queued keyboard scroll would dismiss the popover if it were opened in this frame.
            opening.current = requestAnimationFrame(() => {
              opening.current = undefined;
              setOpen(true);
            });
          }}
        >
          {trigger}
        </Button>
      }
    />
  );
}

function MenuExample() {
  const [selection, setSelection] = useState('rename');
  return (
    <Sample state="Closed, open, selected, and disabled rows">
      <CatalogueMenu
        trigger="Open menu"
        items={menuItems}
        selectedId={selection}
        label="Example menu"
        onSelect={setSelection}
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
  const [mode, setMode] = useState<'closed' | 'default' | 'unavailable' | 'loading' | 'error'>(
    'closed',
  );
  const close = () => setMode('closed');
  return (
    <Sample state="Confirmation, unavailable, loading, and error">
      <Button aria-haspopup="dialog" onClick={() => setMode('default')}>
        Open confirmation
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
        <PlateScrim onClose={close} className="catalogue-dialog-scrim">
          <div ref={panel} role="dialog" aria-modal="true" aria-label="Example scrim">
            <Button onClick={close}>Dismiss scrim</Button>
          </div>
        </PlateScrim>
      )}
    </Sample>
  );
}

function MenuRowsExample() {
  const [selected, setSelected] = useState('rename');
  const entries: readonly MenuEntry[] = [
    ...menuItems,
    {
      type: 'choices',
      id: 'direction',
      text: 'Direction',
      selectedId: selected === 'down' ? 'down' : 'up',
      choices: [
        { id: 'up', label: 'Up' },
        { id: 'down', label: 'Down' },
      ],
    },
  ];
  return (
    <Sample state="Label, selected, disabled, separator, destructive, and choices">
      <CatalogueMenu
        trigger="Open menu rows"
        items={entries}
        selectedId={selected}
        label="Example menu rows"
        onSelect={setSelected}
      />
    </Sample>
  );
}

export const overlayExamples: readonly Example[] = [
  {
    name: 'Menu',
    render: () => (
      <>
        <MenuExample />
        <MenuRowsExample />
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
          className="catalogue-tooltip"
          trigger={<Button variant="outline">Sharing details</Button>}
        >
          Only people with access can open this item.
        </Tooltip>
      </Sample>
    ),
  },
];
