import React from 'react';
import type { StepDef } from '../types';
import { semantic } from '../theme';
import {
  CodeOutlined, BuildOutlined, CloudUploadOutlined, HeartOutlined,
  BellOutlined, GlobalOutlined, HourglassOutlined,
  CheckCircleOutlined, LockOutlined,
  FileTextOutlined, RetweetOutlined,
  MessageOutlined, BranchesOutlined, ReloadOutlined, ContainerOutlined,
} from '@ant-design/icons';

/** 步骤类型元数据 */
export interface StepTypeMeta {
  type: string;
  title: string;
  stage: string;
  summary: string;
  icon: React.ReactNode;
  color: string;
  /** 默认步骤定义（新添加时预填） */
  default: Record<string, any>;
  /** 表单字段定义 */
  fields: FormFieldDef[];
  /** 子结构（仅 ssh_deploy） */
  substructs?: SubstructDef[];
}

/** 表单字段定义 */
export interface FormFieldDef {
  name: string;
  label: string;
  /** 控件类型 */
  control:
    | 'input'
    | 'number'
    | 'switch'
    | 'select'
    | 'tags'
    | 'textarea'
    | 'keyvalue'
    | 'imageOverrides'
    | 'resourceDef'
    | 'substruct'
    | 'shellCredentials';
  required?: boolean;
  placeholder?: string;
  tooltip?: string;
  defaultValue?: any;
  /** 针对 select */
  options?: string[];
  /** 针对 ssh_deploy 子结构引用 */
  substruct?: string;
  /** 按凭证能力筛选下拉/补全候选（例如 git_clone / registry_auth / kubeconfig / ssh） */
  credCapability?: string;
  /** 按基础设施资产筛选下拉/补全候选 */
  assetKind?: 'deploy_cluster' | 'oci_registry' | 'helm_repo' | 'helm_version' | 'host_group' | 'ssh_hosts';
  /** 是否提供快捷插入 `cred:<凭证名>.<字段>` 按钮 */
  allowCredRef?: boolean;
}

/** 子结构定义 */
export interface SubstructDef {
  key: string;
  title: string;
  fields: FormFieldDef[];
}

// 步骤类型颜色 —— 派生自 theme.ts 语义色（各 tone 的 dot 色），保持单一色源
const STEP_COLORS = {
  blue: semantic.blue.dot,
  orange: semantic.orange.dot,
  green: semantic.green.dot,
  teal: semantic.teal.dot,
  purple: semantic.purple.dot,
  yellow: semantic.yellow.dot,
  gray: semantic.gray.dot,
  red: semantic.red.dot,
} as const;

/** 步骤类型配置注册表 */
export const STEP_TYPE_CONFIG: Record<string, StepTypeMeta> = {
  git_clone: {
    type: 'git_clone',
    title: 'Git 克隆',
    stage: '基础',
    summary: '克隆 Git 仓库到工作目录。',
    icon: <CodeOutlined />,
    color: STEP_COLORS.blue,
    default: { name: 'clone', url: '' },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'clone' },
      { name: 'url', label: '仓库地址', control: 'input', required: true, placeholder: 'https://gitee.com/owner/repo.git' },
      { name: 'branch', label: '分支', control: 'input', placeholder: '默认使用构建分支' },
      { name: 'credential', label: '凭证名', control: 'input', credCapability: 'git_clone', placeholder: '私有仓库凭证' },
    ],
  },
  kaniko_build: {
    type: 'kaniko_build',
    title: '镜像构建 (image_build / kaniko_build)',
    stage: '基础',
    summary: '在 K8s (Kaniko) 或 Docker/Podman 环境构建并推送镜像，YAML 支持 image_build 与 kaniko_build。',
    icon: <BuildOutlined />,
    color: STEP_COLORS.orange,
    default: { name: 'build', dockerfile: 'Dockerfile', context: '.', destination: '' },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'build' },
      { name: 'dockerfile', label: 'Dockerfile 路径', control: 'input', required: true, placeholder: 'Dockerfile' },
      { name: 'context', label: '构建上下文', control: 'input', required: true, placeholder: '.' },
      { name: 'destination', label: '镜像目标地址', control: 'input', required: true, placeholder: 'registry/org/app:tag' },
      { name: 'registry', label: '目标制品仓库（可选）', control: 'input', assetKind: 'oci_registry', placeholder: '优先从制品仓库资产获取认证与域名' },
      { name: 'credential', label: '仓库凭证（回退）', control: 'input', credCapability: 'registry_auth', placeholder: '留空自动继承目标仓库或集群关联镜像仓' },
      { name: 'resources', label: '资源限制', control: 'resourceDef', tooltip: 'CPU 和内存限制' },
      { name: 'timeout_secs', label: '超时秒数', control: 'number', placeholder: '600' },
    ],
  },
  deploy: {
    type: 'deploy',
    title: 'K8s 部署',
    stage: '基础',
    summary: '更新 K8s Deployment 镜像，滚动更新 + 失败回滚。',
    icon: <CloudUploadOutlined />,
    color: STEP_COLORS.green,
    default: { name: 'deploy', namespace: '', deployment: '', image_overrides: [{ container: '', image: '' }] },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'deploy' },
      { name: 'target_cluster', label: '目标部署集群（可选）', control: 'input', assetKind: 'deploy_cluster', placeholder: '选择具备 deploy_target 角色的 K8s 集群' },
      { name: 'kubeconfig_credential', label: 'Kubeconfig 凭证（回退）', control: 'input', credCapability: 'kubeconfig', placeholder: '未选 target_cluster 时可直接指定 kubeconfig 凭证' },
      { name: 'namespace', label: '命名空间', control: 'input', required: true, placeholder: 'sunmao-system' },
      { name: 'deployment', label: 'Deployment 名称', control: 'input', required: true, placeholder: 'my-app' },
      { name: 'image_overrides', label: '镜像覆盖', control: 'imageOverrides', required: true },
    ],
  },
  health_check: {
    type: 'health_check',
    title: '健康检查',
    stage: '基础',
    summary: '轮询 Deployment 就绪（支持跨命名空间 kubeconfig）或纯 HTTP 端点轮询直至健康或超时。',
    icon: <HeartOutlined />,
    color: STEP_COLORS.teal,
    default: { name: 'verify', namespace: '', deployment: '', http_url: '' },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'verify' },
      { name: 'target_cluster', label: '目标检查集群（可选）', control: 'input', assetKind: 'deploy_cluster', placeholder: '选择具备 deploy_target 角色的 K8s 集群' },
      { name: 'namespace', label: '命名空间（可选）', control: 'input', placeholder: '仅检查 Deployment 时必填，如 dbhub' },
      { name: 'deployment', label: 'Deployment 名称（可选）', control: 'input', placeholder: '留空则仅执行 HTTP 轮询探活' },
      { name: 'kubeconfig_credential', label: 'Kubeconfig 凭证名', control: 'input', credCapability: 'kubeconfig', placeholder: '跨集群/跨命名空间检查 Deployment 时填写' },
      { name: 'http_url', label: 'HTTP 检查地址', control: 'input', placeholder: 'http://service:8080/healthz' },
      { name: 'timeout_secs', label: '超时秒数', control: 'number', placeholder: '120' },
      { name: 'poll_interval_secs', label: '轮询间隔秒数', control: 'number', placeholder: '5' },
    ],
  },
  notification: {
    type: 'notification',
    title: '通知',
    stage: '阶段一',
    summary: '发送 IM 卡片通知或 Webhook POST；auto 模式自动识别飞书/钉钉/企微/Slack。',
    icon: <BellOutlined />,
    color: STEP_COLORS.purple,
    default: { name: 'notify', url: '', channel: 'auto' },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'notify' },
      { name: 'url', label: 'Webhook 地址', control: 'input', required: true, allowCredRef: true, placeholder: 'https://open.feishu.cn/... 或 cred:<凭证>.<字段>' },
      { name: 'channel', label: '通知渠道', control: 'select', options: ['auto', 'feishu', 'dingtalk', 'wecom', 'slack', 'generic'], defaultValue: 'auto' },
      { name: 'title', label: '卡片标题', control: 'input', placeholder: '构建完成 #${BUILD_NUMBER}' },
      { name: 'message', label: '卡片正文 (Markdown)', control: 'textarea', placeholder: '状态: ${BUILD_STATUS}' },
      { name: 'secret', label: '加签密钥 (飞书/钉钉)', control: 'input', allowCredRef: true, placeholder: '可选，支持 ${SECRET} 或 cred:<凭证>.<字段>' },
      { name: 'payload', label: '自定义 JSON (generic)', control: 'textarea', placeholder: '{"status":"ok"}' },
    ],
  },
  http_request: {
    type: 'http_request',
    title: 'HTTP 请求',
    stage: '阶段一',
    summary: '可配置方法/头/请求体的 HTTP 请求。',
    icon: <GlobalOutlined />,
    color: STEP_COLORS.blue,
    default: { name: 'http-req', url: '', method: 'GET' },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'http-request' },
      { name: 'url', label: '请求地址', control: 'input', required: true, allowCredRef: true, placeholder: 'https://api.example.com/... 或 cred:<凭证>.<字段>' },
      { name: 'method', label: 'HTTP 方法', control: 'select', options: ['GET', 'POST', 'PUT', 'DELETE', 'PATCH'], defaultValue: 'GET' },
      { name: 'headers', label: '请求头', control: 'keyvalue', allowCredRef: true, tooltip: '自定义 HTTP 头，支持 cred:<凭证>.<字段>' },
      { name: 'body', label: '请求体', control: 'textarea', placeholder: '{"key": "value"}' },
      { name: 'expect_status', label: '期望状态码', control: 'number', placeholder: '200' },
    ],
  },
  wait: {
    type: 'wait',
    title: '等待',
    stage: '阶段一',
    summary: '等待固定时长。',
    icon: <HourglassOutlined />,
    color: STEP_COLORS.yellow,
    default: { name: 'wait', duration_secs: 30 },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'cool-down' },
      { name: 'duration_secs', label: '等待秒数', control: 'number', required: true, placeholder: '30' },
    ],
  },
  shell: {
    type: 'shell',
    title: 'Shell 脚本',
    stage: '阶段二',
    summary: '隔离 Pod 内执行 shell 脚本，可选挂载 kubeconfig 凭证执行跨命名空间 kubectl。',
    icon: <CodeOutlined />,
    color: STEP_COLORS.gray,
    default: { name: 'shell', script: '' },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'run-script' },
      { name: 'script', label: '脚本内容', control: 'textarea', required: true, placeholder: '#!/bin/sh\necho hello' },
      { name: 'image', label: '执行镜像', control: 'input', placeholder: '留空自动继承 default_image / 环境默认镜像（默认 alpine:3.19）' },
      { name: 'env', label: '步骤环境变量', control: 'keyvalue', allowCredRef: true, tooltip: '注入容器/进程环境变量；支持 cred:<凭证名>.<字段>' },
      { name: 'credentials', label: '挂载/注入凭证', control: 'shellCredentials', tooltip: '声明式整组/字段/文件挂载注入任意内置或自定义凭证' },
      { name: 'registry_credential', label: '镜像仓库凭证（可选）', control: 'input', credCapability: 'registry_auth', placeholder: '留空自动继承执行环境关联镜像仓' },
      { name: 'kubeconfig_credential', label: 'Kubeconfig 凭证名', control: 'input', credCapability: 'kubeconfig', placeholder: '可选，只读挂载并注入 KUBECONFIG 环境变量' },
      { name: 'resources', label: '资源限制', control: 'resourceDef' },
      { name: 'timeout_secs', label: '超时秒数', control: 'number', placeholder: '600' },
    ],
  },
  manual_approval: {
    type: 'manual_approval',
    title: '人工审批',
    stage: '阶段三',
    summary: '暂停流水线等待人工批准，支持超时自动失败与挂起通知，批准后从检查点续跑。',
    icon: <CheckCircleOutlined />,
    color: STEP_COLORS.orange,
    default: { name: 'approve', prompt: '', notify_channel: 'auto' },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'approve-prod' },
      { name: 'prompt', label: '审批提示', control: 'input', placeholder: '确认部署到生产环境？' },
      { name: 'approvers', label: '审批人列表', control: 'tags', tooltip: '可批准的用户名列表（逗号分隔），为空则任意用户可批' },
      { name: 'timeout_secs', label: '超时秒数', control: 'number', placeholder: '可选，如 1800（留空不超时）' },
      { name: 'notify_url', label: '审批提醒 Webhook', control: 'input', placeholder: '可选，留空回退流水线通知地址' },
      { name: 'notify_channel', label: '提醒渠道', control: 'select', options: ['auto', 'feishu', 'dingtalk', 'wecom', 'slack', 'generic'], defaultValue: 'auto' },
    ],
  },
  ssh_deploy: {
    type: 'ssh_deploy',
    title: 'SSH 滚动部署',
    stage: '阶段四',
    summary: '面向 VM/裸机的批量滚动部署。',
    icon: <LockOutlined />,
    color: STEP_COLORS.red,
    default: { name: 'rolling-deploy', host_group: '', host_names: [], artifact: { src: '', dest: '' } },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'rolling-deploy' },
      { name: 'host_group', label: '目标主机组（推荐）', control: 'input', assetKind: 'host_group', placeholder: '选择已登记的 SSH 主机组（按成员顺序滚动发布）' },
      { name: 'host_names', label: '目标主机名列表（可选）', control: 'tags', assetKind: 'ssh_hosts', placeholder: '选择一个或多个受管 SSH 主机名' },
      { name: 'credential', label: 'SSH 凭证（裸主机回退）', control: 'input', credCapability: 'ssh', placeholder: '未用主机/主机组台账时填写' },
      { name: 'user', label: 'SSH 用户（裸主机回退）', control: 'input', placeholder: 'root' },
      { name: 'hosts', label: '裸 IP 主机列表（回退）', control: 'textarea', placeholder: '10.0.0.1,10.0.0.2' },
      { name: 'artifact', label: '产物 Artifact', control: 'substruct', substruct: 'artifact' },
      { name: 'strategy', label: '滚动策略', control: 'substruct', substruct: 'strategy' },
      { name: 'hooks', label: '部署钩子', control: 'substruct', substruct: 'hooks' },
      { name: 'health_check', label: '健康检查', control: 'substruct', substruct: 'health_check' },
      { name: 'on_failure', label: '失败策略', control: 'select', options: ['stop', 'rollback', 'continue'], defaultValue: 'stop' },
      { name: 'rollback', label: '回滚定义', control: 'substruct', substruct: 'rollback' },
    ],
    substructs: [
      {
        key: 'strategy',
        title: '滚动策略 (RollingStrategy)',
        fields: [
          { name: 'batch_size', label: '批次大小', control: 'input', placeholder: '1 或 25%', defaultValue: '1' },
          { name: 'pause_between_batches_secs', label: '批次暂停秒数', control: 'number', defaultValue: 0 },
          { name: 'max_failed_hosts', label: '最大失败主机数', control: 'number', defaultValue: 0 },
        ],
      },
      {
        key: 'artifact',
        title: '产物定义 (SshArtifact)',
        fields: [
          { name: 'src', label: '本地路径', control: 'input', required: true, placeholder: 'dist/app.tar.gz' },
          { name: 'dest', label: '远程路径', control: 'input', required: true, placeholder: '/opt/app/releases/${BUILD_NUMBER}/app' },
        ],
      },
      {
        key: 'hooks',
        title: '部署钩子 (SshHooks)',
        fields: [
          { name: 'pre_stop', label: '停止前钩子', control: 'textarea', placeholder: '从 LB 摘除等' },
          { name: 'deploy', label: '部署命令', control: 'textarea', placeholder: '切换软链、重启服务等' },
          { name: 'post_start', label: '启动后钩子', control: 'textarea', placeholder: '注册到 LB 等' },
        ],
      },
      {
        key: 'health_check',
        title: '远程健康检查 (SshHealthCheck)',
        fields: [
          { name: 'url', label: '检查地址', control: 'input', required: true, placeholder: 'http://${HOST}:8080/healthz' },
          { name: 'expect_status', label: '期望状态码', control: 'number', defaultValue: 200 },
          { name: 'interval_secs', label: '轮询间隔秒数', control: 'number', defaultValue: 5 },
          { name: 'timeout_secs', label: '超时秒数', control: 'number', defaultValue: 60 },
        ],
      },
      {
        key: 'rollback',
        title: '回滚定义 (RollbackDef)',
        fields: [
          { name: 'scope', label: '回滚范围', control: 'select', options: ['batch', 'all'], defaultValue: 'batch' },
          { name: 'script', label: '回滚脚本', control: 'textarea', required: true, placeholder: '切回上一版本软链等' },
        ],
      },
    ],
  },
  // ---- DSL: 模板渲染 + for_each ----
  render_template: {
    type: 'render_template',
    title: '模板渲染',
    stage: 'DSL',
    summary: '读取工作区内的模板，用 minijinja (白名单) 渲染后写出。取代 shell sed -i 变量替换。',
    icon: <FileTextOutlined />,
    color: STEP_COLORS.purple,
    default: { name: 'render-cfg', template: 'tpl/app.conf.j2', output: 'out/app.conf' },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'render-cfg' },
      { name: 'template', label: '模板路径', control: 'input', required: true, placeholder: 'tpl/app.conf.j2（相对 work_dir）' },
      { name: 'output', label: '输出路径', control: 'input', required: true, placeholder: 'out/app.conf（相对 work_dir，不能含 ..）' },
      { name: 'vars', label: '额外变量', control: 'keyvalue', allowCredRef: true, placeholder: '覆盖 env 中的同名变量，支持 cred:<凭证>.<字段>' },
    ],
  },
  for_each: {
    type: 'for_each',
    title: '循环（for_each）',
    stage: 'DSL',
    summary: '对 items 求值为列表，逐项执行子步骤。执行前展开，控制流不感知循环。',
    icon: <RetweetOutlined />,
    color: STEP_COLORS.teal,
    default: { name: 'loop-hosts', items: '10.0.0.1,10.0.0.2', var: 'host', steps: [] },
    fields: [
      { name: 'name', label: '循环名称', control: 'input', required: true, placeholder: 'loop-hosts' },
      { name: 'items', label: 'items 表达式', control: 'input', required: true, placeholder: '逗号串 / from_yaml("[..]") / ${HOSTS}' },
      { name: 'var', label: '迭代变量名', control: 'input', placeholder: '默认 item' },
      { name: 'steps', label: '子步骤', control: 'substruct', substruct: 'for_each_steps' },
    ],
    substructs: [
      {
        key: 'for_each_steps',
        title: '子步骤（循环体）',
        fields: [
          { name: '_nested', label: '循环内步骤', control: 'textarea', required: true, placeholder: 'YAML 中以 steps: 嵌套子步骤；编辑器逐步添加。禁止 manual_approval。' },
        ],
      },
    ],
  },
  print: {
    type: 'print',
    title: '打印',
    stage: '语法',
    summary: '把消息写入构建日志，支持 ${VAR} 参数替换。',
    icon: <MessageOutlined />,
    color: STEP_COLORS.gray,
    default: { name: 'print', message: 'hello ${BUILD_NUMBER}' },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'print' },
      { name: 'message', label: '消息', control: 'input', required: true, placeholder: 'hello ${NAME}' },
    ],
  },
  if: {
    type: 'if',
    title: '条件分支',
    stage: '语法',
    summary: '条件为真执行 then，否则执行 else。',
    icon: <BranchesOutlined />,
    color: STEP_COLORS.purple,
    default: { name: 'branch', condition: '${FLAG} == "yes"', then_steps: [], else_steps: [] },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'branch' },
      { name: 'condition', label: '条件', control: 'input', required: true, placeholder: '${FLAG} == "yes"' },
    ],
  },
  while: {
    type: 'while',
    title: 'while 循环',
    stage: '语法',
    summary: '条件为真时重复执行，变假后停止。可用 ${loop_index}。',
    icon: <ReloadOutlined />,
    color: STEP_COLORS.teal,
    default: { name: 'loop', condition: '${loop_index} != "1"', steps: [] },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'loop' },
      { name: 'condition', label: '条件', control: 'input', required: true, placeholder: '${loop_index} != "1"' },
    ],
  },
  container_deploy: {
    type: 'container_deploy',
    title: '容器部署',
    stage: '部署',
    summary: '在 Docker 档幂等替换并启动容器，支持端口、环境变量、卷、重启策略与验活。',
    icon: <ContainerOutlined />,
    color: STEP_COLORS.green,
    default: {
      name: 'deploy-container',
      image: '',
      container_name: '',
      restart_policy: 'unless-stopped',
      pull_policy: 'always',
      health_check_secs: 3,
    },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'deploy-container' },
      { name: 'target_cluster', label: '目标 Docker 集群（可选）', control: 'input', assetKind: 'deploy_cluster', placeholder: '选择具备 deploy_target 角色的 Docker 节点' },
      { name: 'image', label: '镜像', control: 'input', required: true, placeholder: 'registry/org/app:tag' },
      { name: 'container_name', label: '容器名', control: 'input', placeholder: '留空默认 sunmao-<步骤名>' },
      { name: 'ports', label: '端口映射', control: 'tags', placeholder: '输入后回车，如 8080:80' },
      { name: 'env', label: '容器环境变量', control: 'keyvalue', tooltip: '注入容器的环境变量，支持 ${VAR}' },
      { name: 'volumes', label: '挂载卷', control: 'tags', placeholder: '输入后回车，如 /data/app:/app/data:ro' },
      { name: 'network', label: 'Docker 网络', control: 'input', placeholder: '可选，如 app-net' },
      {
        name: 'restart_policy',
        label: '重启策略',
        control: 'select',
        options: ['unless-stopped', 'always', 'on-failure', 'no'],
        defaultValue: 'unless-stopped',
      },
      {
        name: 'pull_policy',
        label: '镜像拉取策略',
        control: 'select',
        options: ['always', 'if_not_present', 'never'],
        defaultValue: 'always',
      },
      { name: 'registry', label: '制品仓库（可选）', control: 'input', assetKind: 'oci_registry', placeholder: '从 OCI 制品仓库继承拉取认证' },
      { name: 'registry_credential', label: '私有镜像仓库凭证名（回退）', control: 'input', credCapability: 'registry_auth', placeholder: '可选，如 harbor-cred' },
      { name: 'health_check_secs', label: '启动验活等待秒数', control: 'number', placeholder: '3 (0-120)', defaultValue: 3 },
    ],
  },
  helm_deploy: {
    type: 'helm_deploy',
    title: 'Helm 部署',
    stage: '部署',
    summary: '临时拉起多版本 Helm 容器执行升级、回滚、卸载或模板渲染，支持跨命名空间与平台托管模板。',
    icon: <CloudUploadOutlined />,
    color: STEP_COLORS.teal,
    default: {
      name: 'helm-release',
      action: 'upgrade',
      release: '',
      namespace: 'sunmao',
      chart: '',
      chart_template: '',
      helm_version: '3.17',
      atomic: true,
      wait: true,
      timeout_secs: 300,
    },
    fields: [
      { name: 'name', label: '步骤名称', control: 'input', required: true, placeholder: 'helm-release' },
      { name: 'target_cluster', label: '目标 K8s 集群（可选）', control: 'input', assetKind: 'deploy_cluster', placeholder: '选择具备 deploy_target 角色的 K8s 集群' },
      {
        name: 'action',
        label: 'Helm 动作',
        control: 'select',
        options: ['upgrade', 'rollback', 'uninstall', 'template'],
        defaultValue: 'upgrade',
      },
      { name: 'release', label: 'Release 名称', control: 'input', required: true, placeholder: 'my-app' },
      { name: 'namespace', label: '目标命名空间', control: 'input', required: true, placeholder: 'prod-ns（支持跨命名空间）' },
      {
        name: 'chart_template',
        label: '平台 Helm 模板名',
        control: 'input',
        placeholder: '引用「模板管理 -> Helm Chart 模板」中的名称（与 Chart 路径二选一）',
      },
      {
        name: 'chart',
        label: 'Chart 路径 / Repo / OCI',
        control: 'input',
        placeholder: 'deploy/helm/app 或 oci://registry/org/chart 或 repo chart 名',
      },
      { name: 'helm_repo', label: '关联制品仓库（可选）', control: 'input', assetKind: 'helm_repo', placeholder: '选择 HTTP Helm / OCI 仓库自动注入地址、认证与 CA' },
      { name: 'repo_url', label: 'HTTP Helm 仓库地址（手填覆盖）', control: 'input', placeholder: '可选，如 https://charts.example.com' },
      { name: 'version', label: 'Chart 版本', control: 'input', placeholder: '远程或 OCI Chart 版本号，如 1.0.0' },
      { name: 'helm_version', label: 'Helm 版本', control: 'input', assetKind: 'helm_version', placeholder: '如 3.14 / 3.17（按工具链基线 helm_images 映射）' },
      { name: 'helm_image', label: 'Helm 镜像覆盖', control: 'input', placeholder: '可选，直接指定完整 Helm 容器镜像' },
      { name: 'values_files', label: 'Values 文件列表', control: 'tags', placeholder: '输入相对工作区路径后回车，如 deploy/helm/values-prod.yaml' },
      { name: 'values_inline', label: '内联 Values (YAML)', control: 'textarea', placeholder: 'replicaCount: 2' },
      { name: 'set', label: '键值覆盖 (--set)', control: 'keyvalue', tooltip: '原生类型键值覆盖（自动识别数值/布尔），支持 ${VAR}' },
      { name: 'set_string', label: '字符串键值覆盖 (--set-string)', control: 'keyvalue', tooltip: '强制按字符串传入（适用于纯数字镜像 Tag 或短 SHA），支持 ${VAR}' },
      { name: 'set_secrets', label: '敏感键值覆盖（脱敏）', control: 'keyvalue', allowCredRef: true, tooltip: '支持 ${VAR} 或 cred:<凭证名>.<字段>，优先级最高，通过临时 Secret 挂载并脱敏日志' },
      { name: 'dependency_update', label: '更新子 Chart 依赖', control: 'switch', defaultValue: false },
      { name: 'kubeconfig_credential', label: 'Kubeconfig 凭证名', control: 'input', credCapability: 'kubeconfig', placeholder: '跨集群或跨命名空间发布时填写；留空使用当前集群 SA' },
      { name: 'registry_credential', label: 'Chart 仓库凭证名', control: 'input', credCapability: 'registry_auth', placeholder: '私有 OCI / HTTP Helm 仓库凭证' },
      { name: 'service_account', label: 'ServiceAccount（可选）', control: 'input', placeholder: '留空默认 sunmao-server' },
      { name: 'create_namespace', label: '自动创建命名空间', control: 'switch', defaultValue: false },
      { name: 'atomic', label: '失败自动回滚 (--atomic)', control: 'switch', defaultValue: true },
      { name: 'wait', label: '等待资源就绪 (--wait)', control: 'switch', defaultValue: true },
      { name: 'dry_run', label: '试跑模式 (--dry-run)', control: 'switch', defaultValue: false },
      { name: 'keep_history', label: '卸载保留历史', control: 'switch', defaultValue: false },
      { name: 'revision', label: '回滚版本号', control: 'number', placeholder: '仅 rollback 使用，留空回滚上一版' },
      { name: 'timeout_secs', label: '超时秒数', control: 'number', defaultValue: 300, placeholder: '300' },
      { name: 'extra_args', label: '附加参数', control: 'tags', placeholder: '可选，如 --cleanup-on-fail' },
      { name: 'resources', label: '资源限制', control: 'resourceDef', tooltip: '临时 Helm Pod CPU 与内存限制' },
    ],
  },
};

/** 根据步骤类型（含语义别名，如 image_build -> kaniko_build）获取元数据 */
export function getStepTypeMeta(type: string): StepTypeMeta | undefined {
  if (type === 'image_build') {
    return STEP_TYPE_CONFIG.kaniko_build;
  }
  return STEP_TYPE_CONFIG[type];
}

/** 获取步骤的概要摘要文本（用于卡片显示） */
export function getStepSummary(step: StepDef): string {
  switch (step.type) {
    case 'git_clone': {
      const repo = step.url ? (step.url.split('/').pop() || step.url) : '项目默认仓库';
      const ref = step.branch ? ` @ ${step.branch}` : '（跟随触发分支）';
      return `${repo}${ref}`;
    }
    case 'kaniko_build':
    case 'image_build':
      return step.destination || '?';
    case 'deploy':
      return `${step.namespace}/${step.deployment}`;
    case 'health_check':
      return step.http_url || step.deployment || '?';
    case 'notification':
      try { return new URL(step.url).host; } catch { return step.url; }
    case 'http_request':
      return `${step.method || 'GET'} ${step.url ? step.url.split('/').pop() : '?'}`;
    case 'wait':
      return `${step.duration_secs}s`;
    case 'shell':
      return step.script ? step.script.split('\n')[0].slice(0, 40) + (step.script.length > 40 ? '...' : '') : '?';
    case 'manual_approval':
      return step.prompt || (step.approvers?.length ? `审批人: ${step.approvers.join(',')}` : '任意用户可批');
    case 'ssh_deploy':
      return `${step.user}@${step.hosts ? (Array.isArray(step.hosts) ? step.hosts.join(',') : step.hosts) : '?'}`;
    case 'render_template':
      return `${step.template} → ${step.output}`;
    case 'for_each':
      return `items=${step.items}${step.var ? ` (var=${step.var})` : ''}`;
    case 'print':
      return step.message || '?';
    case 'if':
      return step.condition || '?';
    case 'while':
      return step.condition || '?';
    case 'container_deploy':
      return step.image || '?';
    case 'helm_deploy': {
      const act = step.action || 'upgrade';
      const src = step.chart_template ? `platform://${step.chart_template}` : (step.chart || '');
      return `${act} ${step.namespace}/${step.release}${src ? ` (${src})` : ''}`;
    }
    default:
      return '?';
  }
}

/** 创建空步骤默认值 */
export function createDefaultStep(type: string): Record<string, any> {
  const config = getStepTypeMeta(type);
  if (!config) return { name: 'step', type };
  return { ...JSON.parse(JSON.stringify(config.default)), type };
}
