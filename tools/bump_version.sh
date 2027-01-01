#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CARGO_TOML="${ROOT_DIR}/Cargo.toml"
CARGO_LOCK="${ROOT_DIR}/Cargo.lock"

read_toml_version() {
  python3 - "$CARGO_TOML" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8").read()
m = re.search(r'(?m)^\[package\].*?^version\s*=\s*"([^"]+)"', text, re.S)
if not m:
    raise SystemExit("version not found in Cargo.toml")
print(m.group(1))
PY
}

read_lock_version() {
  python3 - "$CARGO_LOCK" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8").read()
m = re.search(r'(?m)^\[\[package\]\]\s*\nname = "vargo"\s*\nversion = "([^"]+)"', text)
if not m:
    raise SystemExit("vargo package version not found in Cargo.lock")
print(m.group(1))
PY
}

if [[ "${1:-}" == "--check" ]]; then
  TOML_VER="$(read_toml_version)"
  LOCK_VER="$(read_lock_version)"
  if [[ "$TOML_VER" != "$LOCK_VER" ]]; then
    echo "FAIL: version mismatch (Cargo.toml=$TOML_VER, Cargo.lock=$LOCK_VER)" >&2
    exit 1
  fi
  echo "OK: Cargo.toml and Cargo.lock are synced at v${TOML_VER}"
  exit 0
fi

if [[ $# -ne 1 ]]; then
  echo "Usage: $0 <new-version> | --check" >&2
  exit 2
fi

NEW_VER="$1"
if ! [[ "$NEW_VER" =~ ^[0-9]+\.[0-9]+\.[0-9]+([+-][0-9A-Za-z.-]+)?$ ]]; then
  echo "FAIL: invalid SemVer version '$NEW_VER'" >&2
  exit 2
fi

python3 - "$CARGO_TOML" "$CARGO_LOCK" "$NEW_VER" <<'PY'
import re, sys
toml_path, lock_path, new_ver = sys.argv[1], sys.argv[2], sys.argv[3]

toml_text = open(toml_path, encoding="utf-8").read()
new_toml, n1 = re.subn(
    r'(?m)(^\[package\].*?^version\s*=\s*")([^"]+)(")',
    rf'\g<1>{new_ver}\g<3>',
    toml_text,
    count=1,
    flags=re.S,
)
if n1 != 1:
    raise SystemExit("failed to update Cargo.toml version")
open(toml_path, "w", encoding="utf-8").write(new_toml)

lock_text = open(lock_path, encoding="utf-8").read()
new_lock, n2 = re.subn(
    r'(?m)(^\[\[package\]\]\s*\nname = "vargo"\s*\nversion = ")([^"]+)(")',
    rf'\g<1>{new_ver}\g<3>',
    lock_text,
    count=1,
)
if n2 != 1:
    raise SystemExit("failed to update Cargo.lock version")
open(lock_path, "w", encoding="utf-8").write(new_lock)
PY

echo "OK: bumped Cargo.toml and Cargo.lock to v${NEW_VER}"
