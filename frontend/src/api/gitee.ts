import client from './client';
import type { BranchInfo } from '../types';

export async function getBranches(repoUrl: string, credentialId?: string | null): Promise<BranchInfo[]> {
  const { data } = await client.get('/gitee/branches', {
    params: { repo_url: repoUrl, credential_id: credentialId || undefined },
  });
  return data;
}

export interface GiteeTestResult {
  ok: boolean;
  login?: string | null;
  name?: string | null;
  account_url?: string | null;
  message: string;
}

export async function testGiteeConnection(payload: {
  credential_id?: string;
  cred_type?: string;
  token?: string;
  repo_url?: string;
}): Promise<GiteeTestResult> {
  const { data } = await client.post('/gitee/test', payload);
  return data;
}
