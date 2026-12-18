{{- define "monrustic-agent.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "monrustic-agent.fullname" -}}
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

{{- define "monrustic-agent.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "monrustic-agent.labels" -}}
helm.sh/chart: {{ include "monrustic-agent.chart" . }}
{{ include "monrustic-agent.selectorLabels" . }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{- define "monrustic-agent.selectorLabels" -}}
app.kubernetes.io/name: {{ include "monrustic-agent.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{- define "monrustic-agent.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "monrustic-agent.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{- define "monrustic-agent.secretName" -}}
{{- default (include "monrustic-agent.fullname" .) .Values.existingSecret }}
{{- end }}

{{- define "monrustic-agent.image" -}}
{{- printf "%s:%s" .Values.image.repository (default .Chart.AppVersion .Values.image.tag) }}
{{- end }}

{{/*
agent.yaml without hostname and private_key; the init container adds both per node.
*/}}
{{- define "monrustic-agent.config" -}}
{{- $server := required "server is required, e.g. monitoring.example.com:7071" .Values.server }}
{{- $key := required "serverPublicKey is required (Settings -> Agents in the web interface)" .Values.serverPublicKey }}
{{- $cfg := deepCopy .Values.config }}
{{- $plugins := default dict $cfg.plugins }}
{{- $_ := set $plugins "directory" "/var/lib/monrustic/plugins" }}
{{- $_ := set $cfg "plugins" $plugins }}
{{- $_ := set $cfg "server" $server }}
{{- $_ := set $cfg "server_public_key" $key }}
{{- toYaml $cfg }}
{{- end }}
