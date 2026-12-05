# syntax=docker/dockerfile:1

# ---- 1) Build frontend (Svelte + Vite) ----
FROM node:alpine AS web
WORKDIR /web
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
RUN npm run build

# ---- 2) Build backend (Rust, binary statis musl) ----
FROM rust:alpine AS api
RUN apk add --no-cache musl-dev build-base
WORKDIR /api
COPY backend/Cargo.toml backend/Cargo.lock ./
RUN mkdir src && echo 'fn main(){}' > src/main.rs && cargo build --release && rm -rf src
COPY backend/src ./src
RUN touch src/main.rs && cargo build --release && strip target/release/mgmporto-backend
RUN mkdir /data

# ---- 3) Image akhir: scratch (hanya binary + file statis) ----
FROM scratch
COPY --from=api --chown=65532:65532 /data /data
COPY --from=api /api/target/release/mgmporto-backend /app/mgmporto-backend
COPY --from=web /web/dist /app/dist
ENV ADDR=0.0.0.0:3000 \
    DATABASE_PATH=/data/portfolio.db \
    STATIC_DIR=/app/dist
USER 65532:65532
EXPOSE 3000
ENTRYPOINT ["/app/mgmporto-backend"]
