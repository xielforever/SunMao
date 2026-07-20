import client from './client';
import type { Build, BuildStep, PaginatedResponse } from '../types';

export async function getBuilds(pipelineId: string, page = 1, pageSize = 20): Promise<PaginatedResponse<Build>> {
  const { data } = await client.get(`/pipelines/${pipelineId}/builds`, {
    params: { page, page_size: pageSize },
  });
  return data;
}

export async function getBuild(id: string): Promise<Build & { steps: BuildStep[] }> {
  const { data } = await client.get(`/builds/${id}`);
  return data;
}

export async function cancelBuild(id: string): Promise<void> {
  await client.post(`/builds/${id}/cancel`);
}

export async function retryBuild(id: string): Promise<Build & { steps: BuildStep[] }> {
  const { data } = await client.post(`/builds/${id}/retry`);
  return data;
}

export function getBuildLogsUrl(buildId: string): string {
  return `/api/builds/${buildId}/logs`;
}
