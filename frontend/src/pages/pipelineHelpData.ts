// Pipeline 语法帮助文档数据 —— 页面与编辑器 Drawer 的单一数据源。
//
// 维护约定：新增/修改 step 类型或字段时，必须同步更新本文件，
// 保证网页语法参考与后端 pipeline.rs 定义一致。

/** 字段说明 */
export interface FieldDoc {
  /** 字段名 */
  name: string;
  /** 类型（展示用） */
  type: string;
  /** 是否必填 */
  required: boolean;
  /** 说明 */
  desc: string;
  /** 默认值（可选） */
  default?: string;
}

/** step 类型说明 */
export interface StepDoc {
  /** type 标识 */
  type: string;
  /** 中文标题 */
  title: string;
  /** 阶段（交付阶段标注） */
  stage: string;
  /** 概述 */
  summary: string;
  /** 专有字段（不含公共字段） */
  fields: FieldDoc[];
  /** 最小可用示例 YAML */
  example: string;
}

/** 顶层字段 */
export const TOP_LEVEL_FIELDS: FieldDoc[] = [
  { name: 'name', type: 'string', required: true, desc: 'Pipeline 名称' },
  { name: 'description', type: 'string', required: false, desc: 'Pipeline 描述' },
  { name: 'triggers', type: 'TriggerConfig', required: false, desc: '声明式 Webhook 触发规则（branches / branches_ignore / tags / pull_request / paths / report_commit_status）；省略时仅触发默认分支 Push' },
  { name: 'params', type: 'ParamDef[]', required: false, desc: '构建参数声明，触发时校验并注入为环境变量' },
  { name: 'env', type: 'map<string,string>', required: false, desc: '全局环境变量，可在字段中用 ${KEY} 引用' },
  { name: 'environment', type: 'string', required: false, desc: '点名执行环境。留空则跟随 SunMao 部署环境：有集群用当前集群，只有 Docker 用本机 Docker，都没有用主机。本地/远程 Docker 只在没有集群或点名时使用' },
  { name: 'default_image', type: 'string', required: false, desc: '流水线默认容器镜像（支持 ${VAR} 变量替换），未显式配置 image 的 shell 步骤优先继承该镜像' },
  { name: 'strict_image_runtime', type: 'bool', required: false, desc: '为 true 时，Host 执行档遇显式 shell.image 或 default_image 直接报错拦截（默认 false：日志告警并继续）', default: 'false' },
  { name: 'timeout_secs', type: 'integer', required: false, desc: '流水线主流程总超时秒数（>= 1）；超时后中止主步骤并触发 post.on_failure / post.always' },
  { name: 'steps', type: 'StepDef[]', required: true, desc: '步骤列表，按顺序执行；同 parallel_group 的相邻步骤并行' },
  { name: 'post', type: 'PostHooksDef', required: false, desc: '后置钩子：支持 on_success / on_failure / always 三组收尾步骤（禁止包含 manual_approval）' },
];

/** 构建参数字段 */
export const PARAM_FIELDS: FieldDoc[] = [
  { name: 'name', type: 'string', required: true, desc: '参数名，作为环境变量注入，可用 ${NAME} 引用；不得占用保留内置变量' },
  { name: 'type', type: 'string | bool | choice', required: false, desc: '参数类型', default: 'string' },
  { name: 'default', type: 'string', required: false, desc: '默认值；choice 类型时必须 ∈ options' },
  { name: 'required', type: 'bool', required: false, desc: '是否必填，触发时缺失则拒绝', default: 'false' },
  { name: 'options', type: 'string[]', required: false, desc: 'choice 类型的可选值列表（choice 必填）' },
  { name: 'description', type: 'string', required: false, desc: '参数描述，展示在触发表单' },
];

/** 内置变量 */
export const BUILTIN_VARS: { name: string; desc: string }[] = [
  { name: 'TIMESTAMP', desc: '构建触发时间戳' },
  { name: 'BUILD_NUMBER', desc: '构建序号' },
  { name: 'COMMIT_SHA', desc: '完整 commit SHA' },
  { name: 'COMMIT_SHA_SHORT', desc: '短 commit SHA' },
  { name: 'COMMIT_MSG', desc: '提交信息' },
  { name: 'HOST', desc: '仅 ssh_deploy 作用域：当前部署主机' },
  { name: 'PREV_BUILD_NUMBER', desc: '仅 ssh_deploy 作用域：上一版本号（供回滚）' },
];

/** 公共字段（所有 step 通用，均为可选） */
export const COMMON_FIELDS: FieldDoc[] = [
  { name: 'when', type: 'string', required: false, desc: '条件执行表达式。语法：${VAR} 真值 / ${VAR} == "x" / ${VAR} != "x"，以及 增强语法 ${A} == "x" and ${B} == "y" / or / 函数调用（from_yaml / from_json / upper / lower / default / regex_replace / get / b64encode / b64decode）。为假则跳过该步骤' },
  { name: 'continue_on_error', type: 'bool', required: false, desc: '为 true 时该步骤失败不中止流水线', default: 'false' },
  { name: 'workspace', type: 'bool', required: false, desc: '为 true 时挂载 per-build 共享工作目录，用于产物跨步骤流转', default: 'false' },
  { name: 'parallel_group', type: 'string', required: false, desc: '相同分组名的相邻步骤并行执行（manual_approval 不可用）' },
  { name: 'retries', type: 'integer', required: false, desc: '步骤失败重试次数（0-5）', default: '0' },
  { name: 'retry_delay_secs', type: 'integer', required: false, desc: '每次重试前的等待秒数（1-300）', default: '5' },
];

/** 变量替换与注入顺序说明 */
export const SUBSTITUTION_NOTES: string[] = [
  '所有 step 字段在执行前经 ${VAR} 环境变量替换。',
  '注入顺序：先注入用户参数（params），再注入内置变量；内置变量优先，防止被用户参数覆盖。',
  'ssh_deploy 的 ${HOST} / ${PREV_BUILD_NUMBER} 仅在该步骤作用域内生效，不污染全局 env。',
];

/** 校验规则速查（对应 validate()） */
export const VALIDATION_RULES: string[] = [
  'pipeline name 不能为空，steps 至少一个。',
  '参数名唯一，且不得与保留内置变量（TIMESTAMP/BUILD_NUMBER/COMMIT_SHA/COMMIT_SHA_SHORT/COMMIT_MSG/HOST/PREV_BUILD_NUMBER）冲突。',
  'choice 参数必须声明非空 options；若有 default 则必须 ∈ options。',
  '步骤 name 唯一。',
  'manual_approval 步骤不可携带 parallel_group。',
  'when 表达式超出极小语法（真值 / == / !=）会解析报错。',
    '增强 when / 模板：含 `and` / `or` / `not` / 括号 / 函数调用 / filter 时委托 minijinja 求值。变量名既支持 ${VAR}，也支持原生 VAR（推荐）。',
    'for_each 中禁止 manual_approval；items 表达式上限 100 项，嵌套深度上限 5。',
];

/** 每种 step 类型的字段与示例 */
export const STEP_DOCS: StepDoc[] = [
  {
    type: 'git_clone',
    title: 'Git 克隆',
    stage: '基础',
    summary: '克隆 Git 仓库到工作目录。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名（唯一）' },
      { name: 'url', type: 'string', required: true, desc: '仓库地址' },
      { name: 'branch', type: 'string', required: false, desc: '分支，默认构建分支' },
      { name: 'credential', type: 'string', required: false, desc: '凭证名（私有仓库）' },
    ],
    example: `- type: git_clone
  name: clone
  url: https://gitee.com/x/y.git`,
  },
  {
    type: 'kaniko_build',
    title: '镜像构建 (image_build / kaniko_build)',
    stage: '基础',
    summary: '在 K8s (Kaniko) 或 Docker/Podman 环境构建并推送镜像，YAML 支持 image_build（推荐语义名）与 kaniko_build（向后兼容）。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'dockerfile', type: 'string', required: true, desc: 'Dockerfile 路径' },
      { name: 'context', type: 'string', required: true, desc: '构建上下文' },
      { name: 'destination', type: 'string', required: true, desc: '镜像目标地址' },
      { name: 'credential', type: 'string', required: false, desc: '镜像仓库凭证名（留空自动继承执行环境关联镜像仓）' },
      { name: 'resources', type: '{cpu,memory}', required: false, desc: '资源限制' },
      { name: 'timeout_secs', type: 'number', required: false, desc: '超时秒数' },
    ],
    example: `- type: image_build
  name: build
  dockerfile: docker/Dockerfile.server
  context: .
  destination: \${SWR_REGISTRY}/\${SWR_ORG}/app:\${COMMIT_SHA_SHORT}
  credential: swr-auth`,
  },
  {
    type: 'deploy',
    title: 'K8s 部署',
    stage: '基础',
    summary: '更新 K8s Deployment 镜像，滚动更新 + 失败自动回滚。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'namespace', type: 'string', required: true, desc: 'K8s 命名空间' },
      { name: 'deployment', type: 'string', required: true, desc: 'Deployment 名称' },
      { name: 'image_overrides', type: '{container,image}[]', required: true, desc: '容器镜像覆盖列表' },
    ],
    example: `- type: deploy
  name: deploy
  namespace: sunmao-system
  deployment: sunmao
  image_overrides:
    - container: sunmao-server
      image: \${SWR_REGISTRY}/\${SWR_ORG}/app:\${COMMIT_SHA_SHORT}`,
  },
  {
    type: 'health_check',
    title: '健康检查',
    stage: '基础',
    summary: '轮询 Deployment 就绪或 HTTP 端点直至健康或超时。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'namespace', type: 'string', required: true, desc: 'K8s 命名空间' },
      { name: 'deployment', type: 'string', required: true, desc: 'Deployment 名称' },
      { name: 'http_url', type: 'string', required: false, desc: 'HTTP 健康检查地址' },
      { name: 'timeout_secs', type: 'number', required: false, desc: '超时秒数' },
      { name: 'poll_interval_secs', type: 'number', required: false, desc: '轮询间隔秒数' },
    ],
    example: `- type: health_check
  name: verify
  namespace: sunmao-system
  deployment: sunmao
  http_url: http://sunmao:8080/healthz
  timeout_secs: 120`,
  },
  {
    type: 'notification',
    title: '通知',
    stage: '阶段一',
    summary: '向 Webhook 发送 IM 卡片或自定义 JSON 通知；auto 模式自动识别飞书、钉钉、企微、Slack。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'url', type: 'string', required: true, desc: 'webhook 地址' },
      { name: 'channel', type: 'auto | feishu | dingtalk | wecom | slack | generic', required: false, desc: '通知渠道（默认 auto 按域名识别）', default: 'auto' },
      { name: 'title', type: 'string', required: false, desc: '卡片标题（支持 ${VAR}）' },
      { name: 'message', type: 'string', required: false, desc: '卡片正文（Markdown，支持 ${VAR}）' },
      { name: 'secret', type: 'string', required: false, desc: '加签密钥（支持飞书/钉钉 HMAC-SHA256 加签）' },
      { name: 'payload', type: 'string', required: false, desc: 'generic 渠道自定义 JSON body（默认 {}）' },
    ],
    example: `- type: notification
  name: notify-feishu
  url: https://open.feishu.cn/open-apis/bot/v2/hook/xxx
  channel: auto
  title: "构建完成 #\${BUILD_NUMBER}"
  message: "状态: **\${BUILD_STATUS}**"
  secret: "\${FEISHU_SIGN_SECRET}"`,
  },
  {
    type: 'http_request',
    title: 'HTTP 请求',
    stage: '阶段一',
    summary: '发送可配置方法/头/请求体的 HTTP 请求，可校验期望状态码。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'url', type: 'string', required: true, desc: '请求地址' },
      { name: 'method', type: 'string', required: false, desc: 'HTTP 方法', default: 'GET' },
      { name: 'headers', type: 'map<string,string>', required: false, desc: '请求头' },
      { name: 'body', type: 'string', required: false, desc: '请求体' },
      { name: 'expect_status', type: 'number', required: false, desc: '期望状态码，不匹配则失败' },
    ],
    example: `- type: http_request
  name: notify-start
  url: https://hooks.example.com/x
  method: POST
  body: '{"env":"\${TARGET_ENV}"}'
  expect_status: 200`,
  },
  {
    type: 'wait',
    title: '等待',
    stage: '阶段一',
    summary: '等待固定时长；等待期间响应取消。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'duration_secs', type: 'number', required: true, desc: '等待秒数' },
    ],
    example: `- type: wait
  name: cool-down
  duration_secs: 30`,
  },
  {
    type: 'shell',
    title: 'Shell 脚本',
    stage: '阶段二',
    summary: '在容器（K8s/Docker）或 Host 内执行 shell 脚本。Host 档遇到显式 image 时默认告警，设 strict_image_runtime: true 可严格拦截。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'script', type: 'string', required: true, desc: 'shell 脚本内容' },
      { name: 'image', type: 'string', required: false, desc: '执行镜像（支持 ${VAR} 变量替换；优先级：步骤 image > 流水线 default_image > 环境 image_profile > 全局默认 alpine:3.19）' },
      { name: 'env', type: 'map<string,string>', required: false, desc: '步骤级环境变量；值支持 ${VAR} 或 cred:<凭证名>.<字段>（敏感值通过临时 Secret / 0600 env-file 安全注入）' },
      { name: 'credentials', type: 'list<ShellCredentialBinding>', required: false, desc: '声明式凭证绑定：支持 env_prefix 整组大写注入、env 字段映射，或 field/file_env/mount_path 0400 只读文件挂载' },
      { name: 'registry_credential', type: 'string', required: false, desc: '镜像仓库凭证名（支持 ${VAR}，留空按环境关联仓库自动匹配）' },
      { name: 'kubeconfig_credential', type: 'string', required: false, desc: 'Kubeconfig 凭证名（只读挂载到 /var/run/sunmao-shell/kubeconfig）' },
      { name: 'resources', type: '{cpu,memory}', required: false, desc: '资源限制' },
      { name: 'timeout_secs', type: 'number', required: false, desc: '超时秒数' },
    ],
    example: `- type: shell
  name: build
  image: \${BUILD_REGISTRY}/golang:1.22
  registry_credential: harbor-cred
  env:
    API_KEY: cred:internal-api.value
  credentials:
    - credential: aliyun-oss
      env_prefix: OSS_
    - credential: sign-cert
      field: content
      file_env: SIGN_CERT_PATH
  workspace: true
  script: |
    ./tool --cert "$SIGN_CERT_PATH" --ak "$OSS_ACCESS_KEY_ID"
    CGO_ENABLED=0 GOOS=linux GOARCH=\${GOARCH} go build -o app ./cmd/server`,
  },
  {
    type: 'manual_approval',
    title: '人工审批',
    stage: '阶段三',
    summary: '暂停流水线等待人工批准（suspend-to-DB，不占用并发槽）；批准后从检查点续跑。不可并行。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'prompt', type: 'string', required: false, desc: '审批提示语' },
      { name: 'approvers', type: 'string[]', required: false, desc: '可批准人列表；为空则任意登录用户可批' },
      { name: 'timeout_secs', type: 'number', required: false, desc: '审批超时秒数（>= 1）；超时自动置为 failed（留空不超时）' },
      { name: 'notify_url', type: 'string', required: false, desc: '挂起时发送审批提醒卡片的 Webhook URL（留空回退流水线通知地址）' },
      { name: 'notify_channel', type: 'auto | feishu | dingtalk | wecom | slack | generic', required: false, desc: '审批提醒通知渠道', default: 'auto' },
    ],
    example: `- type: manual_approval
  name: approve-prod
  prompt: "确认部署到生产环境？"
  approvers: [alice, bob]
  timeout_secs: 1800
  notify_url: "https://oapi.dingtalk.com/robot/send?access_token=xxx"
  notify_channel: auto
  when: '\${TARGET_ENV} == "prod"'`,
  },
  {
    type: 'ssh_deploy',
    title: 'SSH 滚动部署',
    stage: '阶段四',
    summary: '面向 VM/裸机的批量滚动部署：分批 scp 产物、执行钩子、逐台健康门禁、失败回滚。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'credential', type: 'string', required: true, desc: 'ssh_key 凭证名' },
      { name: 'user', type: 'string', required: true, desc: 'SSH 登录用户' },
      { name: 'hosts', type: 'string[] | string', required: true, desc: '主机列表；支持逗号串（可用 ${PARAM}）自动拆分' },
      { name: 'artifact', type: '{src,dest}', required: true, desc: '产物：src(本地/workspace) → dest(远程路径)' },
      { name: 'strategy', type: 'RollingStrategy', required: false, desc: '滚动策略，见子结构' },
      { name: 'hooks', type: 'SshHooks', required: false, desc: '部署钩子，见子结构' },
      { name: 'health_check', type: 'SshHealthCheck', required: false, desc: '远程健康检查，见子结构' },
      { name: 'on_failure', type: 'rollback | stop | continue', required: false, desc: '失败策略', default: 'stop' },
      { name: 'rollback', type: 'RollbackDef', required: false, desc: '回滚定义，见子结构' },
    ],
    example: `- type: ssh_deploy
  name: rolling-deploy
  credential: prod-ssh-key
  user: deploy
  hosts: \${DEPLOY_HOSTS}
  workspace: true
  strategy: { batch_size: 1, pause_between_batches_secs: 5, max_failed_hosts: 0 }
  artifact: { src: app, dest: /opt/app/releases/\${BUILD_NUMBER}/app }
  hooks:
    deploy: 'ln -sfn /opt/app/releases/\${BUILD_NUMBER} /opt/app/current && sudo systemctl restart app'
  health_check: { url: 'http://\${HOST}:8080/healthz', expect_status: 200, interval_secs: 3, timeout_secs: 90 }
  on_failure: rollback
  rollback: { scope: all, script: 'ln -sfn /opt/app/releases/\${PREV_BUILD_NUMBER} /opt/app/current && sudo systemctl restart app' }`,
  },
  // ---- DSL 新构件 ----
  {
    type: 'render_template',
    title: '模板渲染（DSL）',
    stage: 'DSL',
    summary: '读取工作区内的模板，用白名单 minijinja 环境渲染后写出。取代裸 shell 的 sed -i 变量替换。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'template', type: 'string', required: true, desc: '模板路径（相对 work_dir）' },
      { name: 'output', type: 'string', required: true, desc: '输出路径（相对 work_dir，不得含 ..）' },
      { name: 'vars', type: 'map<string,string>', required: false, desc: '额外变量（覆盖 env）' },
    ],
    example: `- type: render_template
  name: render-cfg
  template: tpl/app.conf.j2
  output: out/app.conf
  vars:
    PORT: "8080"`,
  },
  {
    type: 'for_each',
    title: '循环（DSL）',
    stage: 'DSL',
    summary: '对 items 求值为字符串列表，逐项执行子步骤。在执行前展开，控制流/suspend/resume 不感知循环。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '循环名' },
      { name: 'items', type: 'string', required: true, desc: 'items 表达式：逗号串 / from_yaml("[..]") / ${HOSTS}（最多 100 项）' },
      { name: 'var', type: 'string', required: false, desc: '当前迭代值注入到 env 的变量名', default: 'item' },
      { name: 'steps', type: 'StepDef[]', required: true, desc: '循环体步骤列表；禁止 manual_approval；嵌套深度上限 5' },
    ],
    example: `- type: for_each
  name: loop-hosts
  items: "10.0.0.1,10.0.0.2,10.0.0.3"
  var: host
  steps:
    - type: ssh_deploy
      name: deploy
      credential: prod-ssh-key
      user: deploy
      hosts: \${host}
      artifact: { src: app, dest: /opt/app/app }`,
  },
  {
    type: 'print',
    title: '打印',
    stage: '语法',
    summary: '把消息写入构建日志。message 在执行前做 ${VAR} 参数替换。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'message', type: 'string', required: true, desc: '要打印的消息，可含 ${VAR}' },
    ],
    example: `- type: print
  name: start
  message: "build \${BUILD_NUMBER}"`,
  },
  {
    type: 'if',
    title: '条件分支',
    stage: '语法',
    summary: '条件为真只执行 then_steps，否则只执行 else_steps。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'condition', type: 'string', required: true, desc: '条件表达式，如 ${FLAG} == "yes"' },
      { name: 'then_steps', type: 'StepDef[]', required: false, desc: '条件为真时执行的步骤' },
      { name: 'else_steps', type: 'StepDef[]', required: false, desc: '条件为假时执行的步骤' },
    ],
    example: `- type: if
  name: branch
  condition: '\${SKIP} != "true"'
  then_steps:
    - type: print
      name: taken
      message: then
  else_steps:
    - type: print
      name: skipped
      message: else`,
  },
  {
    type: 'while',
    title: 'while 循环',
    stage: '语法',
    summary: '条件为真时重复执行，变假后停止。每次迭代提供 loop_index，超过 100 次失败。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'condition', type: 'string', required: true, desc: '循环条件，可用 ${loop_index}' },
      { name: 'steps', type: 'StepDef[]', required: true, desc: '循环体' },
    ],
    example: `- type: while
  name: loop
  condition: '\${loop_index} != "1"'
  steps:
    - type: print
      name: tick
      message: "i=\${loop_index}"`,
  },
  {
    type: 'container_deploy',
    title: '容器部署',
    stage: '部署',
    summary: '在 Docker 档（本地或远程 Docker）幂等部署容器：按策略拉取镜像、自动清理同名旧容器、注入端口/环境变量/卷并校验运行状态。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名' },
      { name: 'image', type: 'string', required: true, desc: '要启动的镜像' },
      { name: 'container_name', type: 'string', required: false, desc: '容器名，默认 sunmao-<步骤名>' },
      { name: 'ports', type: 'string[]', required: false, desc: '端口映射列表，如 ["8080:80"]' },
      { name: 'env', type: 'map<string,string>', required: false, desc: '容器环境变量（支持 ${VAR}）' },
      { name: 'volumes', type: 'string[]', required: false, desc: '挂载卷列表，如 ["/data:/app/data:ro"]' },
      { name: 'network', type: 'string', required: false, desc: '指定 Docker 网络名' },
      { name: 'restart_policy', type: 'unless-stopped | always | on-failure | no', required: false, desc: '容器重启策略', default: 'unless-stopped' },
      { name: 'pull_policy', type: 'always | if_not_present | never', required: false, desc: '镜像拉取策略', default: 'always' },
      { name: 'registry_credential', type: 'string', required: false, desc: '私有镜像仓库凭证名' },
      { name: 'health_check_secs', type: 'number', required: false, desc: '启动后等待校验 Running 的秒数', default: '3' },
    ],
    example: `- type: container_deploy
  name: deploy-container
  image: \${IMAGE}
  container_name: app
  ports:
    - "8080:80"
  env:
    APP_ENV: production
  restart_policy: unless-stopped
  pull_policy: always`,
  },
  {
    type: 'helm_deploy',
    title: 'Helm 部署',
    stage: '部署',
    summary: '临时拉起指定版本 Helm 容器，支持跨命名空间、代码仓 Chart、平台托管 Helm 模板、HTTP Repo 与 OCI Registry，支持升级/回滚/卸载/模板渲染与敏感值脱敏。',
    fields: [
      { name: 'name', type: 'string', required: true, desc: '步骤名（唯一）' },
      { name: 'action', type: 'upgrade | rollback | uninstall | template', required: false, desc: '执行动作（upgrade 为 helm upgrade --install）', default: 'upgrade' },
      { name: 'release', type: 'string', required: true, desc: 'Helm Release 名称' },
      { name: 'namespace', type: 'string', required: true, desc: '目标命名空间（支持跨命名空间）' },
      { name: 'chart_template', type: 'string', required: false, desc: 'SunMao 平台托管的 Helm Chart 模板名（与 chart 二选一）' },
      { name: 'chart', type: 'string', required: false, desc: '工作区 Chart 路径、HTTP Repo chart 名、oci://... 或 platform://<模板名>' },
      { name: 'repo_url', type: 'string', required: false, desc: '远程 HTTP Helm 仓库地址' },
      { name: 'version', type: 'string', required: false, desc: '远程/OCI Chart 版本号' },
      { name: 'helm_version', type: 'string', required: false, desc: 'Helm CLI 版本（如 3.14 / 3.17，按 Nacos executor.helm_images 映射）' },
      { name: 'helm_image', type: 'string', required: false, desc: '直接指定 Helm 容器镜像（优先级高于 helm_version）' },
      { name: 'values_files', type: 'string[]', required: false, desc: '工作区 values 文件列表（按序 -f 传入）' },
      { name: 'values_inline', type: 'string', required: false, desc: '内联 YAML values 内容' },
      { name: 'set', type: 'map<string,string>', required: false, desc: '原生类型键值覆盖（--set，自动识别数值/布尔，支持 ${VAR}）' },
      { name: 'set_string', type: 'map<string,string>', required: false, desc: '强制字符串键值覆盖（--set-string，适用于纯数字镜像 Tag/短 SHA，支持 ${VAR}）' },
      { name: 'set_secrets', type: 'map<string,string>', required: false, desc: '敏感键值覆盖（优先级高于 set/set_string；支持 ${VAR} 或 cred:<凭证名>.<字段>，挂载临时 Secret 并脱敏日志）' },
      { name: 'dependency_update', type: 'bool', required: false, desc: '仅本地 Chart：执行 upgrade/template 前自动运行 helm dependency update', default: 'false' },
      { name: 'kubeconfig_credential', type: 'string', required: false, desc: '加密存储的 kubeconfig 凭证名（跨集群/跨命名空间；留空走当前集群 SA）' },
      { name: 'registry_credential', type: 'string', required: false, desc: '私有 OCI / HTTP Helm 仓库凭证名（OCI 留空可自动继承执行环境绑定仓库）' },
      { name: 'create_namespace', type: 'bool', required: false, desc: '目标命名空间不存在时自动创建', default: 'false' },
      { name: 'atomic', type: 'bool', required: false, desc: 'upgrade 失败自动回滚', default: 'true' },
      { name: 'wait', type: 'bool', required: false, desc: '等待资源就绪', default: 'true' },
      { name: 'dry_run', type: 'bool', required: false, desc: '试跑不真正变更集群', default: 'false' },
      { name: 'revision', type: 'number', required: false, desc: '仅 rollback 使用，目标版本（留空回滚上一版）' },
      { name: 'timeout_secs', type: 'number', required: false, desc: '超时秒数', default: '300' },
    ],
    example: `- type: helm_deploy
  name: release-web
  action: upgrade
  release: demo-web
  namespace: prod-ns
  chart_template: web-service
  helm_version: "3.17"
  create_namespace: true
  atomic: true
  wait: true
  set:
    image.tag: "\${BRANCH}-\${BUILD_NUMBER}"
  set_secrets:
    db.password: "cred:pg-secret.password"
  kubeconfig_credential: prod-cluster-kc`,
  },
];

/** DSL 内置函数 / 过滤器（render_template / 增强 when / for_each.items 共用） */
export const DSL_FUNCTIONS: { name: string; desc: string; example: string }[] = [
  { name: 'from_json', desc: '解析 JSON 字符串为对象', example: "from_json('{\"a\":1}') | get('a')" },
  { name: 'from_yaml', desc: '解析 YAML 字符串为对象', example: "from_yaml('[1,2,3]') | length" },
  { name: 'get(obj, "a.b")', desc: '按点路径取子字段；缺路径返回 undefined', example: "get(payload, 'user.id') | default('n/a')" },
  { name: 'b64encode / b64decode', desc: 'Base64 编解码', example: "b64encode('hello')" },
  { name: 'upper / lower', desc: '大小写转换（过滤器）', example: '{{ NAME | upper }}' },
  { name: 'default(value)', desc: '缺值兜底（过滤器）', example: '{{ MISSING | default("fallback") }}' },
  { name: 'regex_replace', desc: '正则替换（过滤器）', example: "{{ TAG | regex_replace('^v', '') }}" },
];

/** DSL 设计边界说明 */
export const DSL_NOTES: string[] = [
  '现有 ${VAR} 替换与 for_each / render_template / 增强 when 共存；不接管所有字符串。',
  'minijinja 仅暴露白名单函数；不提供文件系统/网络/全局副作用函数。',
  'render 输出受 1 MiB 上限保护；模板源受 256 KiB 上限保护。',
  'for_each 展开为普通步骤后执行；runner / suspend/resume 无需感知循环。',
  '变量作用域：循环内 var / loop_index 仅在循环体内可见。',
];

/** ssh_deploy 子结构字段 */
export const SSH_SUBSTRUCTS: { title: string; fields: FieldDoc[] }[] = [
  {
    title: 'strategy (RollingStrategy)',
    fields: [
      { name: 'batch_size', type: 'string', required: false, desc: '批次大小，支持整数（"2"）或百分比（"25%"）', default: '"1"' },
      { name: 'pause_between_batches_secs', type: 'number', required: false, desc: '批次间暂停秒数', default: '0' },
      { name: 'max_failed_hosts', type: 'number', required: false, desc: '允许失败的最大主机数', default: '0' },
    ],
  },
  {
    title: 'artifact (SshArtifact)',
    fields: [
      { name: 'src', type: 'string', required: true, desc: '本地产物路径（相对 workspace 或绝对）' },
      { name: 'dest', type: 'string', required: true, desc: '远程目标路径' },
    ],
  },
  {
    title: 'hooks (SshHooks)',
    fields: [
      { name: 'pre_stop', type: 'string', required: false, desc: '停止前钩子（如从 LB 摘除）' },
      { name: 'deploy', type: 'string', required: false, desc: '部署命令（切换软链、重启服务等）' },
      { name: 'post_start', type: 'string', required: false, desc: '启动后钩子（如注册到 LB）' },
    ],
  },
  {
    title: 'health_check (SshHealthCheck)',
    fields: [
      { name: 'url', type: 'string', required: true, desc: '健康检查地址（可用 ${HOST}）' },
      { name: 'expect_status', type: 'number', required: false, desc: '期望状态码', default: '200' },
      { name: 'interval_secs', type: 'number', required: false, desc: '轮询间隔秒数', default: '5' },
      { name: 'timeout_secs', type: 'number', required: false, desc: '总超时秒数', default: '60' },
    ],
  },
  {
    title: 'rollback (RollbackDef)',
    fields: [
      { name: 'scope', type: 'all | batch', required: false, desc: 'all=回滚全部已更新+当前失败台；batch=仅当前批', default: 'batch' },
      { name: 'script', type: 'string', required: true, desc: '回滚脚本（如切回上一版本软链）' },
    ],
  },
];

/** 端到端示例 */
export const END_TO_END_EXAMPLES: { title: string; yaml: string }[] = [
  {
    title: '镜像构建 → K8s 部署',
    yaml: `name: build-and-deploy
env:
  SWR_REGISTRY: swr.cn-east-2.myhuaweicloud.com
  SWR_ORG: dx_x2era
steps:
  - type: git_clone
    name: clone
    url: https://gitee.com/x/y.git
  - type: kaniko_build
    name: build
    dockerfile: docker/Dockerfile.server
    context: .
    destination: \${SWR_REGISTRY}/\${SWR_ORG}/app:\${COMMIT_SHA_SHORT}
    credential: swr-auth
  - type: deploy
    name: deploy
    namespace: sunmao-system
    deployment: sunmao
    image_overrides:
      - container: sunmao-server
        image: \${SWR_REGISTRY}/\${SWR_ORG}/app:\${COMMIT_SHA_SHORT}
  - type: health_check
    name: verify
    namespace: sunmao-system
    deployment: sunmao
    http_url: http://sunmao:8080/healthz`,
  },
  {
    title: '带参数 + 审批的条件流水线',
    yaml: `name: conditional-pipeline
params:
  - name: TARGET_ENV
    type: choice
    options: [staging, prod]
    default: staging
    required: true
  - name: SKIP_TESTS
    type: bool
    default: "false"
steps:
  - type: shell
    name: test
    image: golang:1.22
    when: '\${SKIP_TESTS} != "true"'
    script: go test ./...
  - type: manual_approval
    name: approve-prod
    when: '\${TARGET_ENV} == "prod"'
    approvers: [ops-lead]
  - type: notification
    name: done
    url: https://hooks.example.com/done`,
  },
  {
    title: 'Go 二进制 → 多机滚动部署',
    yaml: `name: go-server-rolling-deploy
params:
  - { name: DEPLOY_HOSTS, type: string, default: "10.0.0.1,10.0.0.2,10.0.0.3" }
  - { name: GOARCH, type: string, default: amd64 }
steps:
  - type: shell
    name: build
    image: golang:1.22
    workspace: true
    script: |
      CGO_ENABLED=0 GOOS=linux GOARCH=\${GOARCH} go build -trimpath -o app ./cmd/server
      go test ./...
  - type: ssh_deploy
    name: rolling-deploy
    credential: prod-ssh-key
    user: deploy
    hosts: \${DEPLOY_HOSTS}
    workspace: true
    strategy: { batch_size: 1, pause_between_batches_secs: 5, max_failed_hosts: 0 }
    artifact: { src: app, dest: /opt/app/releases/\${BUILD_NUMBER}/app }
    hooks:
      pre_stop:  'curl -sf -X POST "http://lb.internal/deregister?host=\${HOST}"; sleep 3'
      deploy:    'ln -sfn /opt/app/releases/\${BUILD_NUMBER} /opt/app/current && sudo systemctl restart app'
      post_start:'curl -sf -X POST "http://lb.internal/register?host=\${HOST}"'
    health_check: { url: 'http://\${HOST}:8080/healthz', expect_status: 200, interval_secs: 3, timeout_secs: 90 }
    on_failure: rollback
    rollback: { scope: all, script: 'ln -sfn /opt/app/releases/\${PREV_BUILD_NUMBER} /opt/app/current && sudo systemctl restart app' }`,
  },
  {
    title: '多版本原生 Helm 发布（平台模板 + 跨命名空间）',
    yaml: `name: helm-multi-version-release
params:
  - name: TARGET_NS
    type: string
    default: sunmao
    required: true
  - name: HELM_VER
    type: choice
    options: ["3.14", "3.17"]
    default: "3.17"
steps:
  - type: helm_deploy
    name: release-app
    action: upgrade
    release: demo-web
    namespace: \${TARGET_NS}
    chart_template: demo-service
    helm_version: \${HELM_VER}
    atomic: true
    wait: true
    set:
      image.tag: "latest"
    set_secrets:
      app.token: "cred:demo-secret.token"`,
  },
  {
    title: 'Webhook 过滤 + 超时 + 步骤重试 + post 收尾',
    yaml: `name: guarded-ci
triggers:
  branches: ["main", "release/*"]
  branches_ignore: ["release/legacy-*"]
  tags: ["v*"]
  pull_request:
    enabled: true
    target_branches: ["main"]
  paths: ["backend/**", "frontend/**"]
  report_commit_status: true
timeout_secs: 1800
steps:
  - type: git_clone
    name: clone
    url: https://gitee.com/org/repo.git
    workspace: true
    retries: 2
    retry_delay_secs: 5
  - type: shell
    name: test
    workspace: true
    script: cargo test --workspace
post:
  on_failure:
    - type: notification
      name: alert
      url: https://hooks.example.com/ci-fail
  always:
    - type: print
      name: summary
      message: "build \${BUILD_NUMBER} finished with status=\${BUILD_STATUS}"`,
  },
];
