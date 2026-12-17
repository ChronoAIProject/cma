import { useRef, type ReactNode } from 'react';
import { Button } from '../../ui/Button';
import actions from '../ServiceActions.module.css';
import { Form } from '../../ui/Form';
import { ChannelSaveFeedback } from '../channelForm/ChannelSaveFeedback';
import { object, records } from '../channelForm/model';
import { hasInvalidProfile } from './contracts/profile';
import type { DraftPreview } from './configurationPreview';
import { HmacCredentialsScope, CredentialsFields } from './CredentialFields';
import { ValidationMessageScope } from './FieldIssues';
import { focusInvalidField } from './StudioFields';
import { IssueSummary } from './IssueSummary';
import { ConsumerPolicyFields, RoutingFields } from './RoutingFields';
import { AgentPanel, GroupingFields } from './AgentPanel';
import { ReplyFields } from './ReplyFields';
import { ConnectionPanel, ChannelIdentity } from './ConnectionPanel';
import { Wizard } from './Wizard';
import { useStudioSession } from './useStudioSession';

type Props = Parameters<typeof useStudioSession>[0] & {
  readonly renderEditor?: (editor: ReactNode, preview: () => DraftPreview) => ReactNode;
  readonly onCancel?: () => void;
  readonly createHeader?: ReactNode;
};

export function ChannelStudio({ renderEditor, onCancel, createHeader, ...props }: Props) {
  const {
    section = { kind: 'channel' },
    active = true,
    writable = true,
    ownerSubject = '',
    initialDraft,
  } = props;
  const studio = useStudioSession(props);
  const editor = useRef<HTMLDivElement>(null);
  const {
    baseline,
    channelForm,
    create,
    pending,
    busy,
    error,
    notice,
    savedProducer,
    defaultModel,
    limitErrors,
    invalidRouting,
    activeConsumer,
    activeConsumerPath,
    editDraft,
    editCredentials,
    editRouting,
    navigation,
    submitRequest,
  } = studio;
  const { draft, credentials, routing } = channelForm;
  const additional = section.kind === 'consumer' && section.id !== 'default';
  const invalidProfile =
    section.kind === 'consumer' && hasInvalidProfile(object(draft.profile), false);
  const fieldsProps = {
    value: draft,
    onChange: editDraft,
    credentials: { value: credentials, onChange: editCredentials },
  };
  const feedback = (
    <ChannelSaveFeedback
      notice={notice}
      activation={baseline?.native_discord_activation?.detail}
      pending={pending !== undefined}
      busy={busy}
      writable={writable}
      producerPending={pending?.section.kind === 'producer' ? pending : undefined}
      producerVersion={
        section.kind === 'producer' && savedProducer?.index === section.index
          ? savedProducer.version
          : undefined
      }
      onRetry={studio.retry}
      onCheck={studio.check}
    />
  );
  const locked = !writable || pending !== undefined || busy;
  const errors = pending || busy ? new Map<string, string>() : channelForm.errors;
  function saveForm(
    scope: 'channel' | 'routing',
    label: string,
    invalid: boolean,
    controls: ReactNode,
  ) {
    return (
      <Form
        className={`service-form ${actions.actionGrid}`}
        data-studio-scope={scope === 'channel' ? 'definition' : 'routing'}
        onInvalidCapture={focusInvalidField}
        onSubmit={(event) => {
          event.preventDefault();
          studio.submit(scope);
        }}
      >
        <fieldset className="channel-form-section" disabled={locked}>
          <ValidationMessageScope value={errors}>{controls}</ValidationMessageScope>
        </fieldset>
        {!pending && (
          <div className="service-actions">
            <Button
              type="submit"
              variant={scope === 'channel' ? 'primary' : 'outline'}
              disabled={locked || invalid}
            >
              {label}
            </Button>
            {channelForm.isDirty && (
              <Button
                variant="outline"
                disabled={locked}
                onClick={() => channelForm.discardScope(scope, section)}
              >
                {scope === 'channel' ? 'Discard configuration changes' : 'Discard routing changes'}
              </Button>
            )}
          </div>
        )}
      </Form>
    );
  }
  const fields = (
    <div className="channel-node-editor" ref={editor}>
      {!additional &&
        saveForm(
          'channel',
          section.kind === 'producer'
            ? 'Save producer'
            : section.kind === 'consumer'
              ? 'Save agent settings'
              : 'Save configuration',
          invalidProfile,
          <HmacCredentialsScope
            draft={draft}
            value={credentials}
            create={false}
            saved={baseline?.definition}
          >
            {section.kind === 'producer' ? (
              <ConnectionPanel
                {...fieldsProps}
                index={section.index}
                facts={studio.facts}
                saved={section.index < (baseline?.definition.sources.length ?? 0)}
                savedCustomExecution={baseline?.definition.durable_custom_execution}
              />
            ) : section.kind === 'consumer' ? (
              <AgentPanel {...fieldsProps} create={false} />
            ) : (
              <>
                <ChannelIdentity {...fieldsProps} saved />
                <GroupingFields {...fieldsProps} />
                <ReplyFields
                  {...fieldsProps}
                  retainedAckDelay={object(baseline?.definition.reply).ack_after_ms}
                />
                <CredentialsFields
                  {...fieldsProps.credentials}
                  title="Channel HMAC credentials"
                  keys={[]}
                  hmac
                />
              </>
            )}
          </HmacCredentialsScope>,
        )}
      {section.kind !== 'producer' &&
        saveForm(
          'routing',
          section.kind === 'channel' ? 'Save routing' : 'Save consumer policy',
          invalidRouting,
          section.kind === 'channel' ? (
            <RoutingFields
              value={routing}
              sources={baseline?.definition.sources}
              onChange={editRouting}
              limitErrors={limitErrors}
            />
          ) : activeConsumer ? (
            <ConsumerPolicyFields
              path={activeConsumerPath}
              value={activeConsumer}
              onChange={(next) =>
                editRouting((current) =>
                  section.id === 'default'
                    ? { ...current, default_consumer: next }
                    : {
                        ...current,
                        consumers: records(current.consumers).map((row) =>
                          row.id === section.id ? next : row,
                        ),
                      },
                )
              }
            />
          ) : (
            <p>This consumer is no longer attached. Select another node.</p>
          ),
        )}
      {(channelForm.issueSummary || error) && (
        <IssueSummary
          issue={channelForm.issueSummary ?? { message: error! }}
          canEdit={!pending && !busy}
          root={editor}
        />
      )}
      {feedback}
    </div>
  );
  return (
    <>
      {create ? (
        <Wizard
          channelForm={channelForm}
          active={active}
          owner={ownerSubject}
          facts={studio.facts}
          busy={busy}
          pending={pending !== undefined}
          restored={initialDraft !== undefined}
          privateFields={initialDraft?.privateFields === true}
          onEdit={editDraft}
          onCredentials={editCredentials}
          onCreate={submitRequest}
          onCancel={onCancel}
          header={createHeader}
          defaultModel={defaultModel}
          feedback={
            error ? (
              <>
                <p role="alert">{error}</p>
                {feedback}
              </>
            ) : (
              feedback
            )
          }
        />
      ) : renderEditor ? (
        renderEditor(fields, studio.preview)
      ) : (
        fields
      )}
      {navigation.prompt}
    </>
  );
}
