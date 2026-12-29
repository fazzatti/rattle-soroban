# syntax=docker/dockerfile:1
# Test-only response extension for the v30.0.1 deployed by the pinned image.
FROM rust:1.96.0-trixie@sha256:58fe97504a0e4cbba5d85599619a589923d3e779472a6fb0840d58d1c4ba99d7 AS rust
FROM golang:1.26.12-trixie@sha256:b2c8c53becd3d01a624909c470eb30447fd04bbdd6785b24dfc6ec9842f73045 AS golang
# Link the native libraries against Ubuntu 24.04, as in Quickstart.
FROM ubuntu:24.04@sha256:541f4bc68ba6724c7bbf055e3f8e9fd1be134f690a5521a22e7904249ed82f09 AS build
COPY --from=rust /usr/local/rustup /usr/local/rustup
COPY --from=rust /usr/local/cargo /usr/local/cargo
COPY --from=golang /usr/local/go /usr/local/go
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:/usr/local/go/bin:$PATH
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential ca-certificates cmake curl git jq libssl-dev ninja-build pkg-config python3
ARG REV=6b6ec60c8bde5a93984b6290065d3882d384b25d
WORKDIR /rpc
RUN curl -fsSL --retry 3 "https://codeload.github.com/stellar/stellar-rpc/tar.gz/$REV" -o /tmp/rpc.tar.gz && \
    echo "fc7965265b776cbbe0199daff7ccf08180039db0338c25f9ff65bf5c27174f3d  /tmp/rpc.tar.gz" | sha256sum -c - && \
    tar -xzf /tmp/rpc.tar.gz --strip-components=1
COPY enable.sh measurements.go measurements_test.go /extension/
ARG JOBS=2
RUN sh /extension/enable.sh && \
    CARGO_BUILD_JOBS="$JOBS" GOMAXPROCS="$JOBS" make REPOSITORY_COMMIT_HASH="$REV" \
      REPOSITORY_VERSION=30.0.1-rattle-metrics REPOSITORY_BRANCH=local-metrics build-stellar-rpc && \
    CGO_CPPFLAGS="-I/root/.zstd/include -I/root/.rocksdb/include -DSQLITE_MAX_LENGTH=2147483647" \
    CGO_LDFLAGS="-L/root/.zstd/lib -L/root/.rocksdb/lib" \
    go test -tags=grocksdb_clean_link -count=1 -run '^TestStandaloneReplyMeters$' ./cmd/stellar-rpc/internal/preflight
FROM stellar/quickstart@sha256:f71acf58972277966ca954ae24c8cec4c028b1dd7e0ee2d588d50e099e6ae14c
COPY --from=build /rpc/stellar-rpc /usr/local/bin/rattle-preflight-rpc
COPY --chmod=755 serve.sh /usr/local/bin/rattle-preflight.sh
COPY protocol-30.json /opt/stellar-default/local/core/etc/config-settings/p30/rattle.json
