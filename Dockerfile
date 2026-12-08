# static musl binary on scratch: a few MB image, a few MB of RAM
FROM rust:alpine AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN cargo build --release && ./target/release/pifiles --test

FROM scratch
COPY --from=build /src/target/release/pifiles /pifiles
USER 1000:1000
EXPOSE 8000
ENTRYPOINT ["/pifiles"]
