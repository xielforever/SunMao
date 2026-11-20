import client from './client';
import type { BranchInfo } from '../types';

export async function getBranches(repoUrl: string): Promise<BranchInfo[]> {
  const { data } = await client.get('/gitee/branches', {
    params: { repo_url: repoUrl },
  });
  return data;
}
