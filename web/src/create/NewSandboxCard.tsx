import { Presence } from '../ui/Presence';
import { useContext, useRef, useState } from 'react';
import { checkCreateAccount } from '../auth/createAccount';
import { SandboxCredentialSetup } from '../auth/SandboxCredentialSetup';
import {
  checkCredentialRecoveryOwner,
  CredentialAccountError,
  needsSandboxCredentialSetup,
} from '../auth/credentialSetup';
import type { CmaWebClient } from '../api/client';
import type { SandboxDetail } from '../api/types';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { SandboxFundingNotice } from '../usage/SandboxFundingNotice';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { Modal } from '../ui/Modal';
import type { CreationClient, CreationProfile } from './client';
import { ProfilePicker } from './ProfilePicker';
import { TrustConfirmation } from './TrustConfirmation';
import { useCreationCommand } from './transaction';
import { useConnectionGate } from '../connections/useConnectionGate';
import '../profiles/ProfileControls.css';
import './Create.css';

export function NewSandboxCard({
  client,
  catalog,
  initial,
  onCreated,
  onClose,
}: {
  readonly client: CmaWebClient;
  readonly catalog: CreationClient;
  readonly initial?: CreationProfile;
  readonly onCreated: (sandbox: SandboxDetail) => void;
  readonly onClose: () => void;
}) {
  const funding = useContext(SandboxFundingContext);
  const [profile, setProfile] = useState(initial?.kind === 'sandbox' ? initial : undefined);
  const [confirmed, setConfirmed] = useState(false);
  const [name, setName] = useState('');
  const command = useCreationCommand(onCreated);
  const connections = useConnectionGate();
  const credentialOwner = useRef<string | undefined>(undefined);
  const [expectedSubject, setExpectedSubject] = useState<string>();
  const [accountChecked, setAccountChecked] = useState(false);
  const needsSignIn = command.failure?.credentialSetupRequired === true && !accountChecked;
  const nameInvalid = new TextEncoder().encode(name.trim()).length > 64 || /[\r\n\0]/.test(name);
  const ready =
    profile !== undefined && (!profile.requiresConfirmation || confirmed) && !nameInvalid;
  const submit = () => {
    if (funding?.blocked || !ready || profile === undefined || needsSignIn) return;
    if (command.failure?.uncertain) {
      command.retry();
      return;
    }
    setAccountChecked(false);
    const input = {
      sandboxProfile: { id: profile.revision.profileId, revision: profile.revision.revision },
      name: name.trim() || undefined,
      trustConfirmed: profile.requiresConfirmation ? confirmed : undefined,
      commandsDigest: profile.requiresConfirmation ? profile.revision.digest : undefined,
    };
    connections.run(
      { type: 'sandbox_profile', profile: input.sandboxProfile },
      ({ owner }) =>
        void command.submit(async (options, retrying) => {
          try {
            await checkCredentialRecoveryOwner(credentialOwner.current, options.signal);
            if (retrying) await checkCreateAccount(client.readCreateAccount, owner, options.signal);
            options.signal?.throwIfAborted();
            return await client.createSandbox(input, options);
          } catch (cause) {
            if (needsSandboxCredentialSetup(cause) || cause instanceof CredentialAccountError)
              setAccountChecked(false);
            throw cause;
          }
        }),
    );
  };
  if (connections.pending) return connections.dialog;
  return (
    <Modal
      open
      title="New sandbox"
      onClose={onClose}
      dismissible={!command.locked}
      footer={
        <>
          <Button disabled={command.locked} onClick={onClose}>
            Back
          </Button>
          <Button
            variant="primary"
            disabled={
              command.pending ||
              needsSignIn ||
              (!command.failure?.uncertain && (funding?.blocked || !ready))
            }
            onClick={command.failure?.uncertain ? command.retry : submit}
          >
            {command.pending
              ? 'Creating'
              : command.failure?.uncertain
                ? 'Retry creation'
                : 'Create sandbox'}
          </Button>
        </>
      }
    >
      <form
        className="create-form"
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <SandboxFundingNotice funding={funding} />
        <ProfilePicker
          client={catalog}
          kind="sandbox"
          value={profile}
          disabled={command.locked}
          onChange={(value) => {
            setProfile(value?.kind === 'sandbox' ? value : undefined);
            setConfirmed(false);
          }}
        />
        {profile === undefined ? null : (
          <TrustConfirmation
            profile={profile}
            confirmed={confirmed}
            onChange={setConfirmed}
            disabled={command.locked}
          />
        )}
        <div className="create-form__field">
          <label htmlFor="new-sandbox-name">Name (optional)</label>
          <Input
            id="new-sandbox-name"
            value={name}
            disabled={command.locked}
            aria-invalid={nameInvalid || undefined}
            onChange={(event) => setName(event.target.value)}
          />
          {nameInvalid ? (
            <p className="create-error">Use one line no longer than 64 bytes.</p>
          ) : null}
        </div>
        <Presence>
          {command.failure === undefined ||
          (command.failure.credentialSetupRequired && accountChecked) ? null : (
            <p className="create-error" role="alert">
              {command.failure.message}
            </p>
          )}
        </Presence>
        {needsSignIn ? (
          <SandboxCredentialSetup
            expectedSubject={expectedSubject}
            onChecked={(subject) => {
              credentialOwner.current ??= subject;
              setExpectedSubject(credentialOwner.current);
              setAccountChecked(true);
            }}
          />
        ) : null}
      </form>
    </Modal>
  );
}
