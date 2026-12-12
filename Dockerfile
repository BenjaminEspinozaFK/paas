# Imagen única de la plataforma: API (con la UI) y operator.
#   docker build -t paas .
# El chart elige qué binario ejecutar en cada Deployment.

# ---- UI ----
FROM node:24-alpine AS client
WORKDIR /src/client
RUN corepack enable
COPY client/package.json client/pnpm-lock.yaml ./
RUN --mount=type=cache,target=/root/.local/share/pnpm/store pnpm install --frozen-lockfile
COPY client/ ./
RUN pnpm build

# ---- Binarios ----
FROM rust:1-slim-bookworm AS server
WORKDIR /src/server
COPY server/ ./
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/server/target \
    cargo build --release --locked -p paas-api -p paas-operator \
 && mkdir /out && cp target/release/paas-api target/release/paas-operator /out/

# ---- Runtime: sin shell ni gestor de paquetes, usuario sin privilegios ----
FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=server /out/ /usr/local/bin/
COPY --from=client /src/client/build /usr/share/paas/web
ENV PAAS_WEB_DIR=/usr/share/paas/web \
    PAAS_API_ADDR=0.0.0.0:8090
# Numérico: así Kubernetes puede verificar `runAsNonRoot`.
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/paas-api"]
