# Runs a static rlp binary on Alpine. By default it is built from the source;
# releases pass `--build-arg BINARY=prebuilt` and copy the musl binaries of
# the release from dist/<arch>/rlp, so no Rust is compiled under emulation.
# `--build-arg PROFILE=dev` builds without optimizations, in a fraction of the
# time.
ARG BINARY=source

FROM rust:1.100-alpine@sha256:32a83df904469aab3f407865ed2339ca88d1b86933d5f467c53c0624d9a965d8 AS source

# aws-lc-rs needs a C compiler and the musl headers.
RUN apk add --no-cache musl-dev

ARG PROFILE=release
WORKDIR /src
COPY . .
# Cargo writes the profile dev to target/debug.
RUN cargo build --profile "$PROFILE" --locked --bin rlp \
    && dir=$([ "$PROFILE" = dev ] && echo debug || echo "$PROFILE") \
    && cp "target/$dir/rlp" /usr/local/bin/rlp


FROM scratch AS prebuilt
ARG TARGETARCH
COPY dist/${TARGETARCH}/rlp /usr/local/bin/rlp


# BuildKit only builds the stage that is used.
FROM ${BINARY} AS binary


FROM alpine:3.25@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc

LABEL com.docker.desktop.mcp="true"
LABEL com.docker.desktop.mcp.name="review-loop"
# The MCP Registry checks that the image belongs to the server it lists.
LABEL io.modelcontextprotocol.server.name="io.github.udondan/review-loop"

# apk upgrade pulls fixes for Alpine packages released after the base image.
# The user has a home directory: rlp finds its directories from there.
RUN apk upgrade --no-cache \
    && adduser -D -u 10001 rlp \
    && mkdir /data \
    && chown 10001 /data
COPY --from=binary /usr/local/bin/rlp /usr/local/bin/rlp
USER 10001

# The configuration, the rules and the recorded findings live in /data; mount
# a volume there to keep them. A container has no `gh`: the token comes from
# GH_TOKEN.
ENV XDG_CONFIG_HOME=/data/config
ENV XDG_STATE_HOME=/data/state
VOLUME /data

# `docker run udondan/review-loop <command>` runs the CLI; without a command
# the image starts the MCP server, which is what the Docker MCP Toolkit
# expects.
ENTRYPOINT ["rlp"]
CMD ["mcp"]
