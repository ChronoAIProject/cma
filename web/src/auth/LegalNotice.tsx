import type { LegalTerms } from './types';

export function LegalDocumentLink({
  kind,
  terms,
}: {
  readonly kind: 'terms' | 'privacy';
  readonly terms: LegalTerms;
}) {
  const agreement = kind === 'terms';
  return (
    <a
      href={agreement ? terms.termsUrl : terms.privacyUrl}
      target="_blank"
      rel="noopener noreferrer"
    >
      {agreement ? 'Terms of Service' : 'Privacy Notice'}
    </a>
  );
}

/** The sentence that accompanies every way into an account when terms are published. */
export function LegalNotice({
  terms,
  className,
}: {
  readonly terms: LegalTerms;
  readonly className?: string;
}) {
  return (
    <p className={className}>
      By continuing, you agree to the <LegalDocumentLink kind="terms" terms={terms} /> and
      acknowledge the <LegalDocumentLink kind="privacy" terms={terms} />.
    </p>
  );
}
