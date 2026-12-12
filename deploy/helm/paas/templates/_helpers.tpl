{{- define "paas.fullname" -}}
{{- if contains .Chart.Name .Release.Name -}}
{{- .Release.Name | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- printf "%s-%s" .Release.Name .Chart.Name | trunc 63 | trimSuffix "-" -}}
{{- end -}}
{{- end }}

{{/* Etiquetas comunes; `component` distingue api, operator, postgres, registry. */}}
{{- define "paas.labels" -}}
helm.sh/chart: {{ .root.Chart.Name }}-{{ .root.Chart.Version }}
app.kubernetes.io/managed-by: {{ .root.Release.Service }}
app.kubernetes.io/version: {{ .root.Chart.AppVersion | quote }}
{{ include "paas.selectorLabels" . }}
{{- end }}

{{- define "paas.selectorLabels" -}}
app.kubernetes.io/name: {{ .root.Chart.Name }}
app.kubernetes.io/instance: {{ .root.Release.Name }}
app.kubernetes.io/component: {{ .component }}
{{- end }}

{{- define "paas.image" -}}
{{ .Values.image.repository }}:{{ .Values.image.tag | default .Chart.AppVersion }}
{{- end }}

{{/* Dónde se publican las imágenes construidas. */}}
{{- define "paas.registry" -}}
{{- if .Values.registry.enabled -}}
{{ include "paas.fullname" . }}-registry.{{ .Release.Namespace }}.svc.cluster.local:5000
{{- else -}}
{{ required "registry.host es obligatorio con registry.enabled=false" .Values.registry.host }}
{{- end -}}
{{- end }}

{{/* Contenedores sin privilegios (compatibles con Pod Security "restricted"). */}}
{{- define "paas.containerSecurity" -}}
allowPrivilegeEscalation: false
readOnlyRootFilesystem: true
capabilities:
  drop: [ALL]
{{- end }}

{{- define "paas.podSecurity" -}}
runAsNonRoot: true
seccompProfile:
  type: RuntimeDefault
{{- end }}

{{/* Configuración que comparten la API y el operator. */}}
{{- define "paas.sharedEnv" -}}
- name: PAAS_REGISTRY
  value: {{ include "paas.registry" . | quote }}
- name: PAAS_BUILDS_NAMESPACE
  value: {{ .Values.builds.namespace | quote }}
{{- with .Values.github.appId }}
- name: PAAS_GITHUB_APP_ID
  value: {{ . | quote }}
- name: PAAS_GITHUB_PRIVATE_KEY_PATH
  value: /etc/paas/github/private-key.pem
{{- end }}
{{- end }}

{{/* Clave privada de la GitHub App, montada como archivo. */}}
{{- define "paas.githubVolumes" -}}
{{- if .Values.github.appId }}
volumes:
  - name: github
    secret:
      secretName: {{ required "github.existingSecret es obligatorio con github.appId" .Values.github.existingSecret }}
{{- end }}
{{- end }}

{{- define "paas.githubMounts" -}}
{{- if .Values.github.appId }}
volumeMounts:
  - name: github
    mountPath: /etc/paas/github
    readOnly: true
{{- end }}
{{- end }}

{{- define "paas.extraEnv" -}}
{{- range $name, $value := . }}
- name: {{ $name }}
  value: {{ $value | quote }}
{{- end }}
{{- end }}
