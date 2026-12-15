import { useState } from 'react';
import { Button } from '../../ui/Button';
import { Modal } from '../../ui/Modal';
import { DocsLink } from '../../services/DocsLink';

export function ComputerToolsHelp() {
  const [open, setOpen] = useState(false);
  return (
    <span
      onKeyDown={(event) => {
        if (open && event.key === 'Escape') {
          event.preventDefault();
          event.stopPropagation();
          setOpen(false);
        }
      }}
    >
      <Button size="sm" onClick={() => setOpen(true)}>
        About Computer tools
      </Button>
      <Modal open={open} title="About Computer tools" onClose={() => setOpen(false)}>
        <h3>Desktop Sandbox</h3>
        <p>
          Live screen and browser controls require a Desktop Sandbox. Start or switch to a Desktop
          Sandbox.
        </p>
        <h3>Files</h3>
        <p>
          File browsing shows files that your account can access in this environment. Screen and
          file access are separate capabilities. A missing live screen does not mean that your files
          or conversation have been lost.
        </p>
        <p>
          When the conversation is available, you can return to it without enabling Computer tools.
          Temporary availability problems offer a check or retry action when it can help.
        </p>
        <DocsLink view="environments-and-capacity">
          Guide to environments and Computer tools
        </DocsLink>
      </Modal>
    </span>
  );
}
