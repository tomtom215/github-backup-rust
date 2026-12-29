#!/bin/sh
# SPDX-License-Identifier: MIT
# Copyright 2026 Tom F
#
# github-backup-rust container entrypoint.
#
# Goal: stay 100 % backwards-compatible with the existing
# `docker run … github-backup OWNER --all` invocation style while also
# supporting the env-var-only style that the Unraid Community
# Applications WebUI relies on.
#
# Behaviour:
#   * Any positional arguments → forwarded verbatim to `github-backup`.
#     This is what the CLI, docker-compose, and Kubernetes paths use.
#   * No positional arguments  → argv is reconstructed from a small set
#     of env vars that the Unraid template (or any other "fill the form,
#     hit Apply" launcher) sets, each optional:
#         GITHUB_OWNER    – positional OWNER (default: the account the
#                           token belongs to)
#         BACKUP_MODE     – one flag, e.g. --all | --doctor | --check |
#                                   --list-scopes | --verify
#         BACKUP_FLAGS    – free-form trailing flags, split on whitespace
#                           e.g. "--org --concurrency 8 --every 24h"
#   * All three empty → with GITHUB_TOKEN set, a backup of everything the
#     token's account owns (`github-backup` without arguments); without a
#     token, --help so users discover the CLI quickly.
#
# The script is deliberately POSIX shell (`/bin/sh`) so it runs unchanged
# on Alpine, Debian-slim, or any minimal base.

set -eu

# File-creation mask for everything the backup writes.  Default 022 (dirs
# 0755, files 0644).  Unraid users who want shares writable by `nobody`
# over SMB can set `UMASK=000` (the community convention) - see unraid/README.md.
case "${UMASK:-022}" in
    [0-7][0-7][0-7]|[0-7][0-7][0-7][0-7]) umask "${UMASK:-022}" ;;
    *)
        echo "github-backup entrypoint: UMASK must be an octal mask like 022 (got '$UMASK')" >&2
        exit 64
        ;;
esac

# Drop set-but-empty optional variables.  Compose (`VAR=` in .env, or `${VAR-}`)
# and Unraid's DockerMan hand the container `NAME=` for every blank field.
# clap's `env = "..."` treats a *set but empty* variable as a value, so a blank
# BACKUP_ENCRYPT_KEY aborts the run ("must be exactly 64 hex characters") and a
# blank GITHUB_API_URL makes every API call fail.  Treat empty as unset.
# Variables with real values, and variables not listed here, are untouched.
# (`printenv` prints nothing both for an empty and for an unset variable, and
# unsetting an unset variable is a no-op.)
for v in GITHUB_TOKEN GITHUB_API_URL GITHUB_CLONE_HOST GITHUB_OAUTH_CLIENT_ID \
         GITHUB_APP_ID GITHUB_APP_PRIVATE_KEY GITHUB_APP_PRIVATE_KEY_PATH \
         GITHUB_APP_INSTALLATION_ID \
         MIRROR_TOKEN AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN \
         BACKUP_ENCRYPT_KEY BACKUP_NOTIFY_WEBHOOK BACKUP_NOTIFY_FORMAT \
         GITHUB_BACKUP_RESTORE_YES \
         HTTPS_PROXY https_proxy HTTP_PROXY http_proxy ALL_PROXY all_proxy \
         NO_PROXY no_proxy; do
    if [ -z "$(printenv "$v")" ]; then
        unset "$v"
    fi
done

BIN=/usr/local/bin/github-backup

# ── Path: explicit argv ───────────────────────────────────────────────
# Users who set `command:` in Compose, supply trailing args to
# `docker run`, or pass args via Kubernetes `args:` land here.  We do
# not interpret anything and just exec — this is the documented contract.
if [ "$#" -gt 0 ]; then
    exec "$BIN" "$@"
fi

# ── Path: env-var-driven argv (Unraid CA WebUI workflow) ──────────────
# BACKUP_MODE is one flag.  Rejecting anything that does not start with `--`
# catches the easy typo `all` for `--all` before it is taken as an owner name.
case "${BACKUP_MODE:-}" in
    ""|--*) ;;
    *)
        echo "github-backup entrypoint: BACKUP_MODE must start with -- (got '$BACKUP_MODE')" >&2
        exit 64
        ;;
esac

# The values are split on whitespace into separate arguments, so multi-token
# BACKUP_FLAGS works.  Nothing is evaluated by a shell: `;`, `|`, `$(...)` and
# quotes reach the binary as literal characters (so write
# `--include-repos rust-*`, not `--include-repos 'rust-*'`).  Pathname
# expansion is switched off so a pattern such as `rust-*` is not expanded
# against the working directory.
set -f
# shellcheck disable=SC2086
set -- ${GITHUB_OWNER:-} ${BACKUP_MODE:-} ${BACKUP_FLAGS:-}

# Nothing set and no credential: print --help so the operator can read it
# inside the container.  With a credential (a token, GH_TOKEN, or a GitHub
# App), no arguments back up the credential's account.
if [ "$#" -eq 0 ] && [ -z "${GITHUB_TOKEN:-}" ] && [ -z "${GH_TOKEN:-}" ] \
    && [ -z "${GITHUB_APP_ID:-}" ]; then
    exec "$BIN" --help
fi

exec "$BIN" "$@"
