import { useQuery } from '@tanstack/react-query';
import { getProject } from '../api/projects';
import { getPipeline } from '../api/pipelines';
import { getBuild } from '../api/builds';
import type { Build } from '../types';

/** 按 ID 获取项目（含缓存） */
export function useProject(id?: string) {
  return useQuery({
    queryKey: ['project', id],
    queryFn: () => getProject(id!),
    enabled: !!id,
  });
}

/** 按 ID 获取 Pipeline（含缓存） */
export function usePipeline(id?: string) {
  return useQuery({
    queryKey: ['pipeline', id],
    queryFn: () => getPipeline(id!),
    enabled: !!id,
  });
}

/** 按 ID 获取构建详情 */
export function useBuild(id?: string) {
  return useQuery({
    queryKey: ['build', id],
    queryFn: () => getBuild(id!),
    enabled: !!id,
  });
}

/** 用获取到的 build data 提取 project_id 和 pipeline_name */
export function useBuildWithRelations(id?: string) {
  const buildQuery = useQuery({
    queryKey: ['build', id],
    queryFn: () => getBuild(id!),
    enabled: !!id,
  });

  const build = buildQuery.data as (Build & { steps: any[] }) | undefined;
  const pipelineId = build?.pipeline_id;
  const { data: pipeline } = usePipeline(pipelineId);

  return {
    ...buildQuery,
    data: build ? { ...build, pipeline_name: pipeline?.name ?? '' } : undefined,
  };
}
