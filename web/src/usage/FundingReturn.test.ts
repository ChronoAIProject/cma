import { expect, it } from 'vitest';
import { billingReturnPath, classifyReturnTarget } from '../auth/returnTarget';
import { fundingCheckoutLink } from './FundingReturn';

const app = 'https://cma.example';
const checkout = (destination: string) =>
  'https://identity.example/top-up?return_to=' + encodeURIComponent(destination);

it('accepts the exact return marker for a fresh owner read', () => {
  expect(classifyReturnTarget(billingReturnPath)).toEqual({
    kind: 'restore',
    target: billingReturnPath,
  });
  const link = checkout(app + billingReturnPath);
  expect(fundingCheckoutLink(link, app)).toBe(link);
});

it.each([
  'https://elsewhere.example/usage?billing_return=1',
  'https://cma.example//usage?billing_return=1',
  'https://cma.example/usage?billing_return=1&billing_return=1',
  'https://cma.example/usage?billing_return=0',
  'https://cma.example/usage?billing_return=1#return',
  'https://cma.example/usage?billing_return=1&next=/agents',
])('rejects a noncanonical checkout return %s', (target) => {
  expect(fundingCheckoutLink(checkout(target), app)).toBeUndefined();
});

it('rejects a repeated top-up return destination', () => {
  const link = checkout(app + billingReturnPath);
  expect(
    fundingCheckoutLink(link + '&return_to=' + encodeURIComponent(app + billingReturnPath), app),
  ).toBeUndefined();
});
