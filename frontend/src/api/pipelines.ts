import client from './client';
import type { Pipeline, PaginatedResponse, PipelineValidateResult } from '../types';

export async function getPipelines(projectId: string, page = 1, pageSize = 20): Promise<PaginatedResponse<Pipeline>> {
  const { data } = await client.get(`/projects/${projectId}/pipelines`, {
    params: { page, page_size: pageSize },
  });
  return data;
}

export async function getPipeline(id: string): Promise<Pipeline> {
  const { data } = await client.get(`/pipelines/${id}`);
  return data;
}

export async function createPipeline(
  projectId: string,
  payload: { name: string; definition_yaml: string }
): Promise<Pipeline> {
  const { data } = await client.post(`/projects/${projectId}/pipelines`, payload);
  return data;
}

export async function updatePipeline(
  id: string,
  payload: { name?: string; definition_yaml?: string }
): Promise<Pipeline> {
  const { data } = await client.put(`/pipelines/${id}`, payload);
  return data;
}

export async function deletePipeline(id: string): Promise<void> {
  await client.delete(`/pipelines/${id}`);
}

export async function triggerBuild(
  pipelineId: string,
  payload?: { branch?: string; params?: Record<string, string> }
): Promise<{ id: string; number: number }> {
  const { data } = await client.post(`/pipelines/${pipelineId}/trigger`, payload || {});
  return data;
}

/**
 * 静态校验 Pipeline YAML（不写库），并返回目标环境与动静分离镜像预检摘要。
 */
export async function validatePipelineYaml(
  definitionYaml: string,
  projectId?: string
): Promise<PipelineValidateResult> {
  const { data } = await client.post(`/pipelines/validate`, {
    definition_yaml: definitionYaml,
    ...(projectId ? { project_id: projectId } : {}),
  });
  return data;
}

/**
 * 基于已存储的 Pipeline definition JSON 做静态镜像与环境风险预检（不写库）。
 */
export async function validatePipelineDefinition(
  definition: unknown,
  projectId?: string
): Promise<PipelineValidateResult> {
  const { data } = await client.post(`/pipelines/validate`, {
    definition,
    ...(projectId ? { project_id: projectId } : {}),
  });
  return data;
}
