import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';

export function DocumentDiscardDialog({
  open,
  onClose,
  onDownload,
  onDiscard,
}: {
  readonly open: boolean;
  readonly onClose: () => void;
  readonly onDownload: () => void;
  readonly onDiscard: () => void;
}) {
  return (
    <Modal
      open={open}
      title="Load the latest document?"
      onClose={onClose}
      footer={
        <>
          <Button variant="outline" onClick={onDownload}>
            Download draft
          </Button>
          <Button variant="danger" onClick={onDiscard}>
            Discard draft and reload
          </Button>
        </>
      }
    >
      <p>Your unsaved changes will be replaced by the latest saved version.</p>
    </Modal>
  );
}
