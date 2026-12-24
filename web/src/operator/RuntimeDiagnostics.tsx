import { useState } from 'react';
import { Button } from '../ui/Button';
import { IconDataOutline16 } from '../ui/icons';
import { Modal } from '../ui/Modal';
import type { OperatorClient } from '../api/operator';
import { BindingHolds } from './BindingHolds';

export function RuntimeDiagnostics({ client }: { readonly client: OperatorClient }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        size="sm"
        icon={<IconDataOutline16 />}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen(true)}
      >
        Diagnostics
      </Button>
      <Modal
        open={open}
        title="Runtime diagnostics"
        onClose={() => setOpen(false)}
        focusHeadingOnOpen
      >
        {open && <BindingHolds client={client} />}
      </Modal>
    </>
  );
}
