# syntax=docker/dockerfile:1.7
# ── Planner Stage ────────────────────────────────────────────────────────────
FROM lukemathwalker/cargo-chef:latest-rust-slim-bookworm AS planner

WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY crates/protocol/Cargo.toml crates/protocol/
COPY crates/api/Cargo.toml crates/api/
COPY crates/core/Cargo.toml crates/core/
COPY crates/cli/Cargo.toml  crates/cli/
COPY crates/channels/Cargo.toml crates/channels/
COPY crates/web/Cargo.toml crates/web/
COPY crates/agent/Cargo.toml crates/agent/
COPY crates/extension/Cargo.toml crates/extension/
COPY crates/desktop/Cargo.toml crates/desktop/

# 为所有 workspace member 创建 dummy src，让 cargo metadata 能解析
RUN mkdir -p crates/protocol/src crates/api/src crates/core/src crates/cli/src crates/channels/src crates/web/src crates/agent/src crates/extension/src crates/desktop/src && \
    echo '' > crates/protocol/src/lib.rs && \
    echo '' > crates/api/src/lib.rs && \
    echo '' > crates/core/src/lib.rs && \
    echo 'fn main() {}' > crates/cli/src/main.rs && \
    echo '' > crates/channels/src/lib.rs && \
    echo '' > crates/web/src/lib.rs && \
    echo '' > crates/agent/src/lib.rs && \
    echo '' > crates/extension/src/lib.rs && \
    echo '' > crates/desktop/src/lib.rs && \
    echo 'fn main() {}' > crates/desktop/src/main.rs

RUN cargo chef prepare --recipe-path recipe.json


# ── Builder Stage ─────────────────────────────────────────────────────────────
FROM lukemathwalker/cargo-chef:latest-rust-slim-bookworm AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
        pkg-config \
        libssl-dev \
        mold \
    && rm -rf /var/lib/apt/lists/*

# 注意：GIT_VERSION 刻意不在此声明。它每次部署都会变，声明在依赖层之前会让
# cargo chef 的依赖缓存整段失效（全量重编 ~10min）。放到最终 cargo build 之前。
ENV RUSTFLAGS="-C link-arg=-fuse-ld=mold"

WORKDIR /app

# ── 依赖编译层（Cargo.lock 不变就命中 Docker layer cache）─────────────────────
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --recipe-path recipe.json -p openatrading-cli

# ── 业务代码编译层 ─────────────────────────────────────────────────────────────
COPY Cargo.toml Cargo.lock ./
# config.example.toml is include_str!'d at compile time by cmd_init / ConfigCheck,
# so it must exist in the build context alongside the source.
COPY config.example.toml ./
COPY crates/ crates/
COPY scripts/build-web-wasm.sh scripts/build-web-wasm.sh
# crates/desktop is a workspace member; its manifest + wasm web assets are built here too.

# Default is unset — build.rs falls back to the version in Cargo.toml.
# Override with: docker build --build-arg GIT_VERSION=v0.x.x ...
ARG GIT_VERSION
# /api/about 里的 git_version 来自 crates/web/build.rs（option_env!），
# 构建上下文无 .git，必须由这里注入。
ARG GIT_COMMIT_SHORT
RUN rustup target add wasm32-unknown-unknown && \
    cargo install wasm-bindgen-cli --version 0.2.130 --locked && \
    cargo build --release -p openatrading-cli && \
    cp target/release/openatrading /usr/local/bin/openatrading && \
    RUSTFLAGS="" bash scripts/build-web-wasm.sh --release


# ── Runtime Stage ─────────────────────────────────────────────────────────────
FROM debian:bookworm-20240612-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates \
        tzdata \
    && rm -rf /var/lib/apt/lists/*

ENV TZ=Asia/Shanghai
RUN ln -snf /usr/share/zoneinfo/$TZ /etc/localtime && echo $TZ > /etc/timezone

COPY --from=builder /usr/local/bin/openatrading /usr/local/bin/openatrading
COPY --from=builder /app/dist/web /srv/openatrading/web
ENV OPENATRADING_WEB_DIR=/srv/openatrading/web

VOLUME /root/.atrading

WORKDIR /app

ENTRYPOINT ["openatrading"]
CMD ["gateway", "run"]
