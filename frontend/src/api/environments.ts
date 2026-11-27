import client from './client';
import type { ExecutionEnvironment } from '../types';

export async function getExecutionEnvironments(): Promise<ExecutionEnvironment[]> {
  const { data } = await client.get('/execution-environments');
  return data;
}

export async function createExecutionEnvironment(payload: {
  name: string;
  kind: 'local_docker' | 'remote_docker';
  docker_host?: string;
  is_default?: boolean;
}): Promise<ExecutionEnvironment> {
  const { data } = await client.post('/execution-environments', payload);
  return data;
}

export async function deleteExecutionEnvironment(id: string): Promise<void> {
  await client.delete(`/execution-environments/${id}`);
}
