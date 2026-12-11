import client from './client';
import type {
  ToolchainBaseline,
  ToolchainHelmVersionOption,
  ToolchainResponse,
} from '../types';

export async function getToolchain(): Promise<ToolchainResponse> {
  const { data } = await client.get('/infrastructure/toolchain');
  return data;
}

export async function updateToolchain(payload: ToolchainBaseline): Promise<ToolchainResponse> {
  const { data } = await client.put('/infrastructure/toolchain', payload);
  return data;
}

export async function resetToolchain(): Promise<ToolchainResponse> {
  const { data } = await client.post('/infrastructure/toolchain/reset');
  return data;
}

export async function getToolchainHelmVersions(): Promise<ToolchainHelmVersionOption[]> {
  const { data } = await client.get('/infrastructure/toolchain/helm-versions');
  return data;
}
