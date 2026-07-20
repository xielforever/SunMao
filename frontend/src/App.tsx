import React from 'react';
import { BrowserRouter, Routes, Route, Navigate } from 'react-router-dom';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { ConfigProvider } from 'antd';
import zhCN from 'antd/locale/zh_CN';
import AppLayout from './components/Layout';
import ErrorBoundary from './components/ErrorBoundary';
import ProjectList from './pages/ProjectList';
import PipelineDetail from './pages/PipelineDetail';
import PipelineEditor from './pages/PipelineEditor';
import BuildDetail from './pages/BuildDetail';
import BuildHistory from './pages/BuildHistory';
import Settings from './pages/Settings';
import Login from './pages/Login';
import AuditLogPage from './pages/AuditLog';

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: 1,
      refetchOnWindowFocus: false,
    },
  },
});

const App: React.FC = () => {
  return (
    <QueryClientProvider client={queryClient}>
      <ConfigProvider locale={zhCN}>
        <ErrorBoundary>
          <BrowserRouter>
          <Routes>
            <Route path="/login" element={<Login />} />
            <Route element={<AppLayout />}>
              <Route path="/" element={<ProjectList />} />
              <Route path="/projects/:projectId" element={<PipelineDetail />} />
              <Route path="/projects/:projectId/pipelines/new" element={<PipelineEditor />} />
              <Route path="/pipelines/:pipelineId/edit" element={<PipelineEditor />} />
              <Route path="/pipelines/:pipelineId/builds" element={<BuildHistory />} />
              <Route path="/builds/:buildId" element={<BuildDetail />} />
              <Route path="/settings" element={<Settings />} />
              <Route path="/audit" element={<AuditLogPage />} />
            </Route>
            <Route path="*" element={<Navigate to="/" replace />} />
          </Routes>
          </BrowserRouter>
        </ErrorBoundary>
      </ConfigProvider>
    </QueryClientProvider>
  );
};

export default App;
