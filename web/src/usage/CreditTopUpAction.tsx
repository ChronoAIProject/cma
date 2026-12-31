import { creditTopUpLink } from '@cma/client';
import { useModelCreditsManagementUrl } from '../auth/context';
import { Link } from '../ui/Link';

export function CreditTopUpAction({ page }: { readonly page?: string }) {
  const trusted = useModelCreditsManagementUrl();
  const href = creditTopUpLink(page, trusted);
  return href ? (
    <Link href={href} target="_blank" rel="noreferrer noopener">
      Add credits in NyxID
    </Link>
  ) : null;
}
