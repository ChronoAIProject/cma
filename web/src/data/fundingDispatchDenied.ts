export class FundingDispatchDenied extends Error {
  constructor() {
    super('The request was held. Your draft is saved.');
    this.name = 'FundingDispatchDenied';
  }
}
