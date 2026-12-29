FROM rust:1.85-slim AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
COPY ui ./ui
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /data
COPY --from=builder /app/target/release/tokenvalve /usr/local/bin/tokenvalve
EXPOSE 8789
ENV TOKENVALVE_HOST=0.0.0.0
ENV TOKENVALVE_PORT=8789
ENV TOKENVALVE_DB=/data/tokenvalve.db
ENTRYPOINT ["tokenvalve"]
CMD ["serve"]
