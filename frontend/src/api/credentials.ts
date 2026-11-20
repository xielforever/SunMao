import client from './client';
import type { Credential, PaginatedResponse } from '../types';

export async function getCredentials(page = 1, pageSize = 20): Promise<PaginatedResponse<Credential>> {
  const { data } = await client.get('/credentials', {
    params: { page, page_size: pageSize },
  });
  return data;
}

export async function createCredential(payload: {
  name: string;
  cred_type: string;
  data: Record<string, unknown>;
}): Promise<Credential> {
  const { data } = await client.post('/credentials', payload);
  return data;
}

export async function deleteCredential(id: string): Promise<void> {
  await client.delete(`/credentials/${id}`);
}
