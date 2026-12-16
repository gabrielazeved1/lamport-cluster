FROM rust:1.100-slim-bookworm AS build
WORKDIR /src

# camada só com dependências: muda pouco e fica em cache
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
 && cargo build --release --locked \
 && rm -rf src

COPY src ./src
RUN touch src/main.rs src/lib.rs && cargo build --release --locked

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/lamport-node /usr/local/bin/lamport-node
USER nonroot
ENV PORT=8080
EXPOSE 8080
HEALTHCHECK --interval=3s --timeout=2s --start-period=3s --retries=3 \
  CMD ["/usr/local/bin/lamport-node", "--healthcheck"]
ENTRYPOINT ["/usr/local/bin/lamport-node"]
