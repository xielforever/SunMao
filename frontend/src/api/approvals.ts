import client from './client';
import type { PendingApproval } from '../types';

export async function getApprovals(): Promise<PendingApproval[]> {
  const { data } = await client.get('/approvals');
  return data;
}
