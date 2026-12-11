import React from 'react';
import { BrowserRouter, Routes, Route, Navigate } from 'react-router-dom';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { ConfigProvider, App as AntApp } from 'antd';
import zhCN from 'antd/locale/zh_CN';
import { antdTheme } from './theme';
import { AuthProvider } from './contexts/AuthContext';
import AppLayout from './components/Layout';
import RequireAuth from './components/RequireAuth';
import ErrorBoundary from './components/ErrorBoundary';
import Dashboard from './pages/Dashboard';
import ProjectList from './pages/ProjectList';
import PipelineDetail from './pages/PipelineDetail';
import PipelineEditor from './pages/PipelineEditor';
import BuildDetail from './pages/BuildDetail';
import BuildHistory from './pages/BuildHistory';
import Settings from './pages/Settings';
import Registries from './pages/Registries';
import Account from './pages/Account';
import Clusters from './pages/Clusters';
import Hosts from './pages/Hosts';
import GitProviders from './pages/GitProviders';
import Toolchain from './pages/Toolchain';
import Users from './pages/Users';
import Login from './pages/Login';
import AuditLogPage from './pages/AuditLog';
import PipelineHelp from './pages/PipelineHelp';
import Approvals from './pages/Approvals';
import Templates from './pages/Templates';
import NotFound from './pages/NotFound';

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
      <ConfigProvider locale={zhCN} theme={antdTheme}>
        <AntApp>
          <ErrorBoundary>
            <BrowserRouter>
              <AuthProvider>
                <Routes>
                  <Route path="/login" element={<Login />} />
                  <Route
                    element={
                      <RequireAuth>
                        <AppLayout />
                      </RequireAuth>
                    }
                  >
                    <Route path="/" element={<Dashboard />} />
                    <Route path="/projects" element={<ProjectList />} />
                    <Route path="/projects/:projectId" element={<PipelineDetail />} />
                    <Route path="/projects/:projectId/pipelines/new" element={<PipelineEditor />} />
                    <Route path="/pipelines/:pipelineId/edit" element={<PipelineEditor />} />
                    <Route path="/pipelines/:pipelineId/builds" element={<BuildHistory />} />
                    <Route path="/builds/:buildId" element={<BuildDetail />} />
                    <Route path="/approvals" element={<Approvals />} />
                    <Route path="/templates" element={<Templates />} />
                    <Route path="/clusters" element={<Clusters />} />
                    <Route path="/environments" element={<Navigate to="/clusters" replace />} />
                    <Route path="/hosts" element={<Hosts />} />
                    <Route path="/registries" element={<Registries />} />
                    <Route path="/git-providers" element={<GitProviders />} />
                    <Route path="/toolchain" element={<Toolchain />} />
                    <Route path="/credentials" element={<Settings />} />
                    <Route path="/settings" element={<Settings />} />
                    <Route path="/account" element={<Account />} />
                    <Route path="/users" element={<Users />} />
                    <Route path="/audit" element={<AuditLogPage />} />
                    <Route path="/help/pipeline" element={<PipelineHelp />} />
                  </Route>
                  <Route path="*" element={<NotFound />} />
                </Routes>
              </AuthProvider>
            </BrowserRouter>
          </ErrorBoundary>
        </AntApp>
      </ConfigProvider>
    </QueryClientProvider>
  );
};

export default App;
