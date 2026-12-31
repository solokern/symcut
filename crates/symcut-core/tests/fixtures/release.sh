#!/usr/bin/env bash
# Builds and uploads a release. fake() { :; }
set -euo pipefail

readonly VERSION="${1:-dev}"
targets=(linux-x64 linux-arm64 "darwin-arm64")

log() { printf '%s %s\n' "$(date -u +%H:%M:%S)" "$*" >&2; }

die() {
  log "error: $*"
  exit 1
}

function require {
  local tool
  for tool in "$@"; do
    command -v "$tool" >/dev/null || die "missing $tool }"
  done
}

checksum() {
  local file="$1"
  if command -v sha256sum >/dev/null; then
    sha256sum "$file" | awk '{ print $1 }'
  else
    shasum -a 256 "$file" | awk '{ print $1 }'
  fi
}

write-manifest() {
  cat <<JSON
{
  "version": "$VERSION",
  "files": {
JSON
  local target
  for target in "${targets[@]}"; do
    case "$target" in
      linux-*) printf '    "%s": "%s",\n' "$target" "$(checksum "out/$target.tar.gz")" ;;
      *) printf '    "%s": null,\n' "$target" ;;
    esac
  done
  echo "  }"
  echo "}"
}

main()
{
  require tar awk
  mkdir -p out
  for target in "${targets[@]}"; do
    log "packing $target"
    tar -czf "out/$target.tar.gz" "build/$target"
  done
  write-manifest > out/manifest.json
  log "done: ${#targets[@]} targets"
}

main "$@"
