#!/usr/bin/env bash
# Put a published `onevcs` at target/tools/onevcs-<version>/onevcs, for the journeys that run
# a released build beside this one over a state root the two share.
#
# It is the wheel PyPI serves, held to the digest recorded here: what such a journey proves is
# a property of that one build. Quiet where it is already there.
set -euo pipefail

version="${1:?usage: scripts/ensure-released-onevcs.sh VERSION}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
into="$root/target/tools/onevcs-$version"
[ ! -x "$into/onevcs" ] || exit 0

fail() {
  printf 'onevcs-cli %s cannot be provisioned: %s\n' "$version" "$1" >&2
  printf 'next: %s\n' "$2" >&2
  exit 1
}

case "$version $(uname -s) $(uname -m)" in
  "0.78.1 Linux x86_64")
    wheel=onevcs_cli-0.78.1-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.whl
    digest=8b3c1a895e94e9ba03bfdfd3b7f5e6ca0cc35cb5a0219935ea31ed0f960026a4 ;;
  "0.78.1 Linux aarch64")
    wheel=onevcs_cli-0.78.1-py3-none-manylinux_2_17_aarch64.manylinux2014_aarch64.whl
    digest=e77234dd41847a0d1debb03626c27b9374d39b764ad58e63418b1a5603624777 ;;
  *)
    fail "no wheel of it is recorded for $(uname -s) $(uname -m)" \
      "add its name and digest, from https://pypi.org/project/onevcs-cli/$version/#files, to this script" ;;
esac

staged="$(mktemp -d)"
trap 'rm -rf "$staged"' EXIT
index="https://pypi.org/pypi/onevcs-cli/$version/json"
curl -fsSL --retry 3 --max-time 120 -o "$staged/index.json" "$index" \
  || fail "$index did not answer" "check access to pypi.org, then re-run 'just bootstrap'"
url="$(grep -o "https://files.pythonhosted.org/[^\"]*/$wheel" "$staged/index.json" | head -n 1 || true)"
[ -n "$url" ] || fail "PyPI lists no $wheel" "check https://pypi.org/project/onevcs-cli/$version/#files"
curl -fsSL --retry 3 --max-time 120 -o "$staged/$wheel" "$url" \
  || fail "$url could not be downloaded" "check access to files.pythonhosted.org, then re-run 'just bootstrap'"
printf '%s  %s\n' "$digest" "$staged/$wheel" | sha256sum --check --status \
  || fail "$wheel is not the file recorded here" "do not run it; compare its digest with PyPI's own"
# A wheel is a zip, and its program is the one file under `<name>.data/scripts/`.
python3 -I -m zipfile -e "$staged/$wheel" "$staged/wheel"
mkdir -p "$into"
install -m 0755 "$staged/wheel/onevcs_cli-$version.data/scripts/onevcs" "$into/.onevcs.staged"
mv -f "$into/.onevcs.staged" "$into/onevcs"
