import { manifest } from 'virtual:web-switch-manifest';
import type { BuildSwitch } from '../shell/switchManifest';
import { Modal } from '../ui/Modal';
import './WebSwitchManifestDialog.css';

function switchInput(entry: BuildSwitch): string {
  if (entry.source === 'default') return 'Unset';
  const value = entry.input === 'invalid' ? 'Invalid input' : String(entry.input);
  const source = entry.source === 'process' ? 'Build environment' : 'Vite env file';
  return `${value} (${source})`;
}

export function WebSwitchManifestDialog({
  onClose,
  getReturnFocus,
}: {
  readonly onClose: () => void;
  readonly getReturnFocus: () => HTMLElement | null;
}) {
  return (
    <Modal
      open
      title="Web build switches"
      description="Build-time settings for this browser bundle."
      onClose={onClose}
      getReturnFocus={getReturnFocus}
    >
      <dl className="web-switch-build">
        <dt>Build SHA</dt>
        <dd>
          <code>{manifest.build.revision || 'Unavailable for this local build'}</code>
        </dd>
        <dt>Registry version</dt>
        <dd>{manifest.registryVersion}</dd>
        <dt>Manifest digest</dt>
        <dd>
          <code>{manifest.digest}</code>
        </dd>
        <dt>Promotion scope</dt>
        <dd>
          {manifest.promotionScope === 'local'
            ? 'Local build'
            : 'Unverified. Check the release receipt.'}
        </dd>
      </dl>
      <ul className="web-switch-list" aria-label="Build switches">
        {manifest.switches.map((entry) => (
          <li key={entry.id}>
            <code>{entry.key}</code>
            <dl className="web-switch-build">
              <dt>Input</dt>
              <dd>{switchInput(entry)}</dd>
              <dt>Default</dt>
              <dd>{String(entry.default)}</dd>
              <dt>Effective</dt>
              <dd>{String(entry.effective)}</dd>
            </dl>
          </li>
        ))}
      </ul>
    </Modal>
  );
}
