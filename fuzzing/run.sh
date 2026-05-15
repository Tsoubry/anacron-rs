#!/usr/bin/env bash
# run.sh — Build the fuzzing container image and run it with rootless podman.
#
# Usage: ./fuzzing/run.sh [options]
#
# Options passed after '--' are forwarded directly to anacron-fuzzer.
# Example:
#   ./fuzzing/run.sh -- --iterations 50000 --seed 42
#
# The output directory on the HOST is created as ./fuzzing-results/ and is
# bind-mounted into the container so that failing test cases persist after
# the container exits.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

IMAGE_NAME="anacron-fuzzer"
HOST_OUTPUT_DIR="${REPO_ROOT}/fuzzing-results"
CONTAINER_OUTPUT_DIR="/home/fuzzer/output"

# ---------------------------------------------------------------------------
# Build
# ---------------------------------------------------------------------------
echo "==> Building container image '${IMAGE_NAME}' from ${REPO_ROOT}"
podman build \
    --tag "${IMAGE_NAME}" \
    --file "${SCRIPT_DIR}/Containerfile" \
    "${REPO_ROOT}"

# ---------------------------------------------------------------------------
# Prepare output directory on the host
# ---------------------------------------------------------------------------
mkdir -p "${HOST_OUTPUT_DIR}"

# ---------------------------------------------------------------------------
# Run
# ---------------------------------------------------------------------------
# Pass any extra arguments (after '--') through to the fuzzer binary.
FUZZER_EXTRA_ARGS=("$@")

echo "==> Running fuzzer (rootless podman, output -> ${HOST_OUTPUT_DIR})"
podman run \
    --rm \
    --userns=keep-id \
    --security-opt=no-new-privileges \
    --volume "${HOST_OUTPUT_DIR}:${CONTAINER_OUTPUT_DIR}:z" \
    "${IMAGE_NAME}" \
    --original /usr/sbin/anacron \
    --rust     /usr/local/bin/anacron-rs \
    --output   "${CONTAINER_OUTPUT_DIR}" \
    "${FUZZER_EXTRA_ARGS[@]+"${FUZZER_EXTRA_ARGS[@]}"}"
