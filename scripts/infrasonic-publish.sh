#!/usr/bin/env bash
# Publish the crates infrasonic builds on, the packages named infrasonic-lactea*, on crates.io in one go: Cargo
# orders them by their dependencies and waits for each to reach the index. Arguments go to `cargo publish`.
#
# A real publish leaves out the crates whose version crates.io has already, so a run that stopped half-way can be
# run again. crates.io takes only a few new crates at a time and answers 429 for the rest; the script then waits
# and goes on with what is left.
#
#   scripts/infrasonic-publish.sh --dry-run                                  # what would go, packed and built
#   CARGO_REGISTRY_TOKEN=… scripts/infrasonic-publish.sh --no-verify         # .github/workflows/release.yml
set -euo pipefail
cd "$(dirname "$0")/.."

# The sparse index's path for a crate name of four letters or more.
index_path() { echo "${1:0:2}/${1:2:2}/$1"; }

dry_run=false
for a in "$@"; do [ "$a" = --dry-run ] && dry_run=true; done

# Fills `packages` with the packages to publish: all of them for a dry run, else those crates.io lacks in their
# version.
pending() {
  packages=()
  local name version index status
  while read -r name version; do
    if ! $dry_run; then
      index=$(curl -sS --retry 3 -w '\n%{http_code}' "https://index.crates.io/$(index_path "$name")")
      status=${index##*$'\n'}
      [[ $status == 200 || $status == 404 ]] || { echo "index.crates.io answered $status for $name" >&2; exit 1; }
      if [[ $status == 200 ]] && jq -e --arg v "$version" 'select(.vers == $v)' <<<"${index%$'\n'*}" >/dev/null; then
        echo "$name $version is on crates.io already"
        continue
      fi
    fi
    packages+=(-p "$name")
  done < <(cargo metadata --no-deps --format-version 1 --locked |
    jq -r '.packages[] | select(.name | startswith("infrasonic-lactea")) | "\(.name) \(.version)"')
}

for attempt in 1 2 3 4 5 6 7 8; do
  pending
  if ((${#packages[@]} == 0)); then
    echo "Nothing left to publish."
    exit 0
  fi
  log=$(mktemp)
  if cargo publish --locked "${packages[@]}" "$@" 2> >(tee "$log" >&2); then
    exit 0
  fi
  grep -q "429 Too Many Requests" "$log" || exit 1
  echo "crates.io wants a pause before more new crates (attempt $attempt); waiting 11 minutes." >&2
  sleep 660
done
exit 1
