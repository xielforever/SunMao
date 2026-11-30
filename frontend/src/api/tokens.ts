import client from './client';
import type { ApiToken, CreateApiTokenRequest, CreateApiTokenResponse } from '../types';

export async function listApiTokens(): Promise<ApiToken[]> {
  const { data } = await client.get('/auth/tokens');
  return data;
}

export async function createApiToken(
  payload: CreateApiTokenRequest
): Promise<CreateApiTokenResponse> {
  const { data } = await client.post('/auth/tokens', payload);
  return data;
}

export async function revokeApiToken(id: string): Promise<void> {
  await client.delete(`/auth/tokens/${id}`);
}
