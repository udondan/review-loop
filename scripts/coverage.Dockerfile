# The container of the pre-push hook: the Rust image, with the toolchain and
# the build directory owned by the user who pushes, so the hook runs as that
# user and not as root. New volumes take this ownership on their first use.
FROM rust:1

ARG UID
ARG GID
RUN mkdir /coverage-target \
    && chown -R "$UID:$GID" /usr/local/cargo /usr/local/rustup /coverage-target
