import type { TriggerContent, TriggerPlacement } from '@cma/client';
import { ReferenceLink } from '../profiles/ReferenceLink';
import { InlineTargetReview } from './InlineTargetReview';
import { TrustDisclosures } from './ContentSteps';
import {
  inlineResultSentence,
  resultSentence,
  reuseExplanation,
  type SelectedProfiles,
} from './model';
import { hasSourceDraft, type SourceDraft } from './sourceDraft';

export function PublishReview({
  content,
  profiles,
  sources,
  sourceDraft,
  revision,
  confirmed,
  disabled,
  onConfirm,
}: {
  readonly content: TriggerContent;
  readonly profiles: SelectedProfiles;
  readonly sources: readonly TriggerPlacement[];
  readonly sourceDraft: SourceDraft;
  readonly revision: number;
  readonly confirmed: boolean;
  readonly disabled: boolean;
  readonly onConfirm: (confirmed: boolean) => void;
}) {
  return (
    <div className="trigger-review">
      <h3>{content.presentation.title || 'Untitled Trigger'}</h3>
      <p>
        {content.target.inline
          ? inlineResultSentence(content.target.inline)
          : resultSentence(profiles)}
      </p>
      <p>{reuseExplanation(content.reuse)}</p>
      {content.target.inline ? (
        <InlineTargetReview target={content.target.inline} />
      ) : (
        <dl>
          {(['sandbox', 'workspace', 'agent'] as const).map((kind) => (
            <div key={kind}>
              <dt>{kind} profile</dt>
              <dd>
                <ReferenceLink
                  kind={kind}
                  id={content.target[`${kind}_profile`].id}
                  name={profiles[kind]?.name}
                />
                , revision {content.target[`${kind}_profile`].revision}
              </dd>
            </div>
          ))}
        </dl>
      )}
      {content.first_message === '' ? null : (
        <div className="trigger-first-message">
          <h3>First message</h3>
          <pre>{content.first_message}</pre>
        </div>
      )}
      <TrustDisclosures profiles={profiles} />
      {sources.length === 0 && !hasSourceDraft(sourceDraft) ? null : (
        <section aria-labelledby="trigger-source-review">
          <h3 id="trigger-source-review">Source URLs</h3>
          <ul className="trigger-placements">
            {sources.map((source) => (
              <li key={source.id}>
                <div>
                  <strong>{source.label || 'Unlabeled placement'}</strong>
                  <p>{source.source_url}</p>
                </div>
              </li>
            ))}
            {hasSourceDraft(sourceDraft) ? (
              <li>
                <div>
                  <strong>{sourceDraft.label || 'Unlabeled placement'}</strong>
                  <p>{sourceDraft.source_url}</p>
                </div>
              </li>
            ) : null}
          </ul>
        </section>
      )}
      <label className="trigger-checkbox">
        <input
          type="checkbox"
          checked={confirmed}
          disabled={disabled}
          onChange={(event) => onConfirm(event.target.checked)}
        />
        Publish revision {revision} of {content.presentation.title || 'this Trigger'}
      </label>
    </div>
  );
}
