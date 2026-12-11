import api from './client';
import type { HelmChartTemplate, HelmChartVersion } from '../types';

export const getHelmCharts = () =>
  api.get<HelmChartTemplate[]>('/helm-charts').then((r) => r.data);

export const getHelmChart = (id: string) =>
  api.get<HelmChartTemplate>(`/helm-charts/${id}`).then((r) => r.data);

export const createHelmChart = (data: {
  name: string;
  version?: string;
  description?: string;
  files: Record<string, string>;
}) => api.post<HelmChartTemplate>('/helm-charts', data).then((r) => r.data);

export const updateHelmChart = (
  id: string,
  data: {
    version?: string;
    description?: string;
    files?: Record<string, string>;
  },
) => api.put<HelmChartTemplate>(`/helm-charts/${id}`, data).then((r) => r.data);

export const deleteHelmChart = (id: string) =>
  api.delete(`/helm-charts/${id}`);

export const getHelmChartVersions = (id: string) =>
  api.get<HelmChartVersion[]>(`/helm-charts/${id}/versions`).then((r) => r.data);

export const getHelmChartVersion = (id: string, version: string) =>
  api.get<HelmChartVersion>(`/helm-charts/${id}/versions/${encodeURIComponent(version)}`).then((r) => r.data);

export const publishHelmChartVersion = (
  id: string,
  data: {
    version: string;
    files: Record<string, string>;
    changelog?: string;
    activate?: boolean;
  },
) => api.post<HelmChartVersion>(`/helm-charts/${id}/versions`, data).then((r) => r.data);

export const rollbackHelmChartVersion = (id: string, version: string) =>
  api.post<HelmChartTemplate>(`/helm-charts/${id}/rollback`, { version }).then((r) => r.data);
