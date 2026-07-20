import client from './client';
import type { Build, BuildStep } from '../types';

export async function getBuilds(pipelineId: string): Promise<Build[]> {
  const { data } = await client.get(`/pipelines/${pipelineId}/builds`);
  return data.items ?? data;
}

export async function getBuild(id: string): Promise<Build & { steps: BuildStep[] }> {
  const { data } = await client.get(`/builds/${id}`);
  return data;
}

export async function cancelBuild(id: string): Promise<void> {
  await client.post(`/builds/${id}/cancel`);
}

export function getBuildLogsUrl(buildId: string): string {
  return `/api/builds/${buildId}/logs`;
}
