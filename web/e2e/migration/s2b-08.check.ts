import {
  registerChannelPartitionRecoveryCases,
  registerUncertainPartitionResetCase,
} from '../channel-partition-recovery.cases';
import { registerChannelProfileRevisionCases } from '../channel-profile-revision.cases';

registerChannelProfileRevisionCases();
registerChannelPartitionRecoveryCases();
registerUncertainPartitionResetCase();
