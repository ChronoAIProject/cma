import { Presence } from '../ui/Presence';
import { useContext, useRef, useState } from 'react';
import { checkCreateAccount } from '../auth/createAccount';
import { useAuthenticatedSubject, useIdentityUncertain } from '../auth/context';
import { SandboxCredentialSetup } from '../auth/SandboxCredentialSetup';
import {
  checkCredentialRecoveryOwner,
  CredentialAccountError,
  needsSandboxCredentialSetup,
} from '../auth/credentialSetup';
import type { CmaWebClient, CommandOptions } from '../api/client';
import type { CreateSandboxInput, SandboxDetail } from '../api/types';
import {
  readSandboxCreate,
  retainSandboxCreate,
  SandboxCreationStorageError,
  sandboxCreationStorageMessage,
  settleSandboxCreate,
} from '../state/sandboxCreateRecovery';
import { SandboxFundingContext } from '../data/sandboxStanding';
import { SandboxFundingNotice } from '../usage/SandboxFundingNotice';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { Modal } from '../ui/Modal';
import { RefusalNotice } from '../ui/RefusalNotice';
import type { CreationClient, CreationProfile } from './client';
import { ProfilePicker } from './ProfilePicker';
import { TrustConfirmation } from './TrustConfirmation';
import { useCreationCommand } from './transaction';
import { useConnectionGate } from '../connections/useConnectionGate';
import { connectionCopy } from '../vocabulary/connect';
import '../profiles/ProfileControls.css';
import './Create.css';

interface SandboxCardProps {
  readonly client: CmaWebClient;
  readonly catalog: CreationClient;
  readonly initial?: CreationProfile;
  readonly opensSandbox?: boolean;
  readonly onCreated: (sandbox: SandboxDetail) => void;
  readonly onClose: () => void;
}

export function NewSandboxCard(props: SandboxCardProps) {
  const owner = useAuthenticatedSubject();
  const identityUncertain = useIdentityUncertain();
  if (!owner && identityUncertain) return null;
  return <SandboxCard key={owner} {...props} owner={owner} />;
}

function SandboxCard({
  client,
  catalog,
  initial,
  opensSandbox,
  onCreated,
  onClose,
  owner,
}: SandboxCardProps & { readonly owner?: string }) {
  const funding = useContext(SandboxFundingContext);
  const [{ stored, storageError }] = useState(() => {
    try {
      return { stored: owner ? readSandboxCreate(owner) : undefined };
    } catch {
      return { storageError: sandboxCreationStorageMessage };
    }
  });
  const [profile, setProfile] = useState(
    initial?.kind === 'sandbox' &&
      (!stored ||
        (initial.revision.profileId === stored.input.sandboxProfile.id &&
          initial.revision.revision === stored.input.sandboxProfile.revision))
      ? initial
      : undefined,
  );
  const [confirmed, setConfirmed] = useState(stored?.input.trustConfirmed ?? false);
  const [name, setName] = useState(stored?.input.name ?? '');
  const credentialOwner = useRef(stored?.credentialOwner);
  const [expectedSubject, setExpectedSubject] = useState(stored?.credentialOwner ?? owner);
  const [accountChecked, setAccountChecked] = useState(false);
  const send = async (
    requestOwner: string,
    input: CreateSandboxInput,
    options: CommandOptions,
    retrying: boolean,
  ) => {
    const key = options.idempotencyKey;
    try {
      options.signal?.throwIfAborted();
      if (owner && !retrying)
        retainSandboxCreate(owner, { input, key, credentialOwner: credentialOwner.current });
      await checkCredentialRecoveryOwner(credentialOwner.current, options.signal);
      if (retrying)
        await checkCreateAccount(client.readCreateAccount, requestOwner, options.signal);
      options.signal?.throwIfAborted();
      if (owner && retrying && readSandboxCreate(owner)?.key !== key)
        throw new SandboxCreationStorageError();
      return await client.createSandbox(input, options);
    } catch (cause) {
      if (
        !options.signal?.aborted &&
        (needsSandboxCredentialSetup(cause) || cause instanceof CredentialAccountError)
      )
        setAccountChecked(false);
      throw cause;
    }
  };
  const command = useCreationCommand(
    onCreated,
    owner
      ? {
          restored: stored && {
            key: stored.key,
            operation: (options, retrying) => send(owner, stored.input, options, retrying),
          },
          settle: (key) => settleSandboxCreate(owner, key),
        }
      : undefined,
  );
  const connections = useConnectionGate(
    true,
    undefined,
    opensSandbox ? connectionCopy.continueOpeningSandbox : connectionCopy.continueCreatingSandbox,
  );
  const needsSignIn = command.failure?.credentialSetupRequired === true && !accountChecked;
  const nameInvalid = new TextEncoder().encode(name.trim()).length > 64 || /[\r\n\0]/.test(name);
  const ready =
    profile !== undefined && (!profile.requiresConfirmation || confirmed) && !nameInvalid;
  const submit = () => {
    if (command.waiting || needsSignIn || storageError) return;
    if (command.failure?.uncertain) {
      command.retry();
      return;
    }
    if (funding?.blocked || !ready || profile === undefined) return;
    setAccountChecked(false);
    const input = {
      sandboxProfile: { id: profile.revision.profileId, revision: profile.revision.revision },
      name: name.trim() || undefined,
      trustConfirmed: profile.requiresConfirmation ? confirmed : undefined,
      commandsDigest: profile.requiresConfirmation ? profile.revision.digest : undefined,
    };
    connections.run(
      { type: 'sandbox_profile', profile: input.sandboxProfile },
      (report) =>
        void command.submit((options, retrying) => send(report.owner, input, options, retrying)),
      false,
      owner,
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
              command.waiting ||
              needsSignIn ||
              !!storageError ||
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
            <RefusalNotice
              className="create-error"
              message={command.failure.message}
              retryAt={command.failure.retryAt}
            />
          )}
        </Presence>
        {storageError ? (
          <p className="create-error" role="alert">
            {storageError}
          </p>
        ) : null}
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
