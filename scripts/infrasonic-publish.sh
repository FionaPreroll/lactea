#!/usr/bin/env bash
# Publish the crates infrasonic builds on, the packages named infrasonic-lactea*, on crates.io in one go: Cargo
# orders them by their dependencies and waits for each to reach the index. Arguments go to `cargo publish`.
#
#   scripts/infrasonic-publish.sh --dry-run                                  # what would go, packed and built
#   CARGO_REGISTRY_TOKEN=… scripts/infrasonic-publish.sh --no-verify         # .github/workflows/release.yml
set -euo pipefail
cd "$(dirname "$0")/.."

packages=()
while read -r name; do packages+=(-p "$name"); done < <(cargo metadata --no-deps --format-version 1 --locked |
  jq -r '.packages[] | select(.name | startswith("infrasonic-lactea")) | .name')
cargo publish --locked "${packages[@]}" "$@"
