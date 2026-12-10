# Todos los comandos usan SOLO el cluster local `paas` (kind).
# Nunca tocan tu ~/.kube/config ni el contexto activo de tu terminal.

CLUSTER    := paas
KUBECONFIG := $(CURDIR)/.kube/paas.yaml
export KUBECONFIG

KUBECTL := kubectl --kubeconfig $(KUBECONFIG)
HELM    := helm --kubeconfig $(KUBECONFIG)
MANIFEST := --manifest-path server/Cargo.toml

.DEFAULT_GOAL := help
.PHONY: help setup cluster cluster-delete ingress db db-stop crd install-crd operator api client client-dev demo demo-delete status test lint audit registry dex api-oidc

help: ## Muestra esta ayuda
	@grep -hE '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | awk 'BEGIN{FS=":.*## "}{printf "  \033[36m%-15s\033[0m %s\n", $$1, $$2}'

setup: cluster install-crd registry db client ## Todo desde cero: cluster, CRDs, registry, base de datos y UI

cluster: ## Crea el cluster kind local + Traefik
	@mkdir -p $(dir $(KUBECONFIG))
	kind create cluster --name $(CLUSTER) --config deploy/kind/cluster.yaml --kubeconfig $(KUBECONFIG)
	@$(MAKE) --no-print-directory ingress

cluster-delete: ## Borra el cluster kind local
	kind delete cluster --name $(CLUSTER) --kubeconfig $(KUBECONFIG)

ingress: ## Instala Traefik como controlador de Ingress
	$(HELM) upgrade --install traefik oci://ghcr.io/traefik/helm/traefik --version 43.1.0 \
		--namespace traefik --create-namespace \
		-f deploy/kind/traefik-values.yaml --wait

REGISTRY_HOST := registry.paas-system.svc.cluster.local:5000
REGISTRY_IP   := 10.96.0.50

registry: ## Registry interno + namespace de builds, y configura el nodo para descargar de él
	$(KUBECTL) apply -f deploy/system/
	$(KUBECTL) -n paas-system rollout status deploy/registry --timeout=120s
	@# El containerd del nodo kind descarga del registry por HTTP usando su IP fija.
	docker exec $(CLUSTER)-control-plane sh -c 'mkdir -p /etc/containerd/certs.d/$(REGISTRY_HOST) && \
		printf "server = \"http://$(REGISTRY_IP):5000\"\n\n[host.\"http://$(REGISTRY_IP):5000\"]\n  capabilities = [\"pull\", \"resolve\"]\n" \
		> /etc/containerd/certs.d/$(REGISTRY_HOST)/hosts.toml'

db: ## Levanta Postgres de desarrollo (localhost:5433)
	docker compose -p paas -f deploy/dev/compose.yaml up -d --wait

dex: ## Proveedor OIDC de prueba (Dex) en http://127.0.0.1:5556/dex
	docker compose -p paas -f deploy/dev/compose.yaml --profile oidc up -d dex

api-oidc: ## API con login OIDC usando el Dex de prueba (`make dex`)
	PAAS_OIDC_ISSUER=http://127.0.0.1:5556/dex PAAS_OIDC_CLIENT_ID=paas \
	PAAS_OIDC_CLIENT_SECRET=paas-dev-secret PAAS_OIDC_NAME="SSO de prueba" \
	PAAS_OIDC_ALLOWED_DOMAINS=uct.cl cargo run $(MANIFEST) -p paas-api

db-stop: ## Detiene Postgres (los datos se conservan)
	docker compose -p paas -f deploy/dev/compose.yaml stop

crd: ## Regenera los CRDs (App, Database) desde el código Rust
	cargo run $(MANIFEST) -q -p paas-operator -- crd > deploy/crds/paas.yaml

install-crd: crd ## Instala/actualiza los CRDs en el cluster
	$(KUBECTL) apply --server-side -f deploy/crds/paas.yaml

operator: ## Ejecuta el operator localmente
	cargo run $(MANIFEST) -p paas-operator

api: ## API + UI compilada en http://127.0.0.1:8090
	cargo run $(MANIFEST) -p paas-api

client: ## Compila la UI (client/build), que luego sirve `make api`
	cd client && pnpm install --frozen-lockfile && pnpm build

client-dev: ## UI con recarga en caliente en http://localhost:5173 (requiere `make api`)
	cd client && pnpm dev

demo: ## Despliega la App de ejemplo
	$(KUBECTL) apply -f examples/hola.yaml

demo-delete: ## Borra la App de ejemplo (y todo lo que creó)
	$(KUBECTL) delete -f examples/hola.yaml

status: ## Muestra las Apps y los recursos que generaron
	$(KUBECTL) get apps.paas.dev -A -o wide
	$(KUBECTL) get deploy,svc,ingress -A -l app.kubernetes.io/managed-by=paas

test: ## Ejecuta los tests
	cargo test $(MANIFEST) --workspace

lint: ## Formato + clippy + svelte-check
	cargo fmt $(MANIFEST) --all --check
	cargo clippy $(MANIFEST) --workspace --all-targets -- -D warnings
	cd client && pnpm check

audit: ## Busca vulnerabilidades conocidas en dependencias (Rust y JS)
	cd server && cargo audit
	cd client && pnpm audit
