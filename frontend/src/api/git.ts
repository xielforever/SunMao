import client from './client';
import type { BranchInfo } from '../types';

export async function getBranches(
  repoUrl: string,
  credentialId?: string | null
): Promise<BranchInfo[]> {
  const { data } = await client.get('/git/branches', {
    params: { repo_url: repoUrl, credential_id: credentialId || undefined },
  });
  return data;
}
