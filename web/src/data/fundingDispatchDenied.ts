import { CmaError } from '@cma/client';

export class FundingDispatchDenied extends CmaError {
  constructor() {
    super('FundingDispatchDenied', 'The request was held. Your draft is saved.');
  }
}
