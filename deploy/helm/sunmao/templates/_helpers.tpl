{{/*
SunMao Chart 通用名称与标签辅助模板
*/}}
{{- define "sunmao.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "sunmao.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{- define "sunmao.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "sunmao.labels" -}}
helm.sh/chart: {{ include "sunmao.chart" . }}
{{ include "sunmao.selectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{- define "sunmao.selectorLabels" -}}
app.kubernetes.io/name: {{ include "sunmao.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app: sunmao
{{- end }}

{{- define "sunmao.serverFullname" -}}
{{- printf "%s-server" (include "sunmao.fullname" .) | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "sunmao.frontendFullname" -}}
{{- printf "%s-frontend" (include "sunmao.fullname" .) | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "sunmao.serverSelectorLabels" -}}
app.kubernetes.io/name: {{ include "sunmao.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/component: server
{{- end }}

{{- define "sunmao.serverLabels" -}}
helm.sh/chart: {{ include "sunmao.chart" . }}
{{ include "sunmao.serverSelectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{- define "sunmao.frontendSelectorLabels" -}}
app.kubernetes.io/name: {{ include "sunmao.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/component: frontend
{{- end }}

{{- define "sunmao.frontendLabels" -}}
helm.sh/chart: {{ include "sunmao.chart" . }}
{{ include "sunmao.frontendSelectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{- define "sunmao.serviceAccountName" -}}
{{- if .Values.rbac.create }}
{{- default "sunmao-server" .Values.rbac.serviceAccountName }}
{{- else }}
{{- default "default" .Values.rbac.serviceAccountName }}
{{- end }}
{{- end }}

{{- define "sunmao.buildNamespace" -}}
{{- default .Release.Namespace .Values.config.executor.buildNamespace }}
{{- end }}

{{- define "sunmao.dbSecretName" -}}
{{- if .Values.postgres.existingSecret }}
{{- .Values.postgres.existingSecret }}
{{- else }}
{{- default "sunmao-db-secret" .Values.postgres.secretName }}
{{- end }}
{{- end }}

{{- define "sunmao.authSecretName" -}}
{{- if .Values.config.auth.existingSecret }}
{{- .Values.config.auth.existingSecret }}
{{- else }}
{{- default "sunmao-auth-secret" .Values.config.auth.secretName }}
{{- end }}
{{- end }}

{{- define "sunmao.nacosSecretName" -}}
{{- if .Values.config.nacos.existingSecret }}
{{- .Values.config.nacos.existingSecret }}
{{- else }}
{{- default "sunmao-nacos-secret" .Values.config.nacos.secretName }}
{{- end }}
{{- end }}

{{/*
是否开启 Nacos 全量配置托管模式：开启后所有 SunMao 平台元数据（含数据库连接与认证/加密密钥）
均从 Nacos sunmao.toml 读取并支持运行期热更新，K8s 侧仅保留 Nacos bootstrap 与连接凭据。
*/}}
{{- define "sunmao.nacosManagedConfig" -}}
{{- if and .Values.config.nacos.enabled .Values.config.nacos.configEnabled .Values.config.nacos.manageAllConfig -}}
true
{{- end -}}
{{- end -}}
