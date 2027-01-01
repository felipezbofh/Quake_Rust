#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
LQ_DIR="${REPO_ROOT}/assets/librequake"

LQ_URL="https://github.com/lavenderdotpet/LibreQuake/releases/download/v0.10-beta/lite.zip"

MIRRORED_ZIP="${REPO_ROOT}/assets/quake_mirrored/quake_mirrored_v1.1.zip"
MIRRORED_URL="https://www.quaddicted.com/files/by-sha256/c2/c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5/quake_mirrored_v1.1.zip"
MIRRORED_MIRROR="https://x901.net/quaddictedfiles/quake_mirrored_v1.1.zip"
MIRRORED_SHA256="c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5"

RJ3_ZIP="${REPO_ROOT}/assets/mc_retrojam3/mc_retrojam3.zip"
RJ3_URL="https://www.quaddicted.com/files/by-sha256/28/28efa4c614cce3a4a470433b56cb3f3972474caa26b2cf12e82dcc9c698416fe/mc_retrojam3.zip"
RJ3_MIRROR="https://x901.net/quaddictedfiles/mc_retrojam3.zip"
RJ3_SHA256="28efa4c614cce3a4a470433b56cb3f3972474caa26b2cf12e82dcc9c698416fe"

JAM_ZIP="${REPO_ROOT}/assets/mc_q30th_jam/mc_q30th_jam.zip"
JAM_URL="https://www.quaddicted.com/files/by-sha256/19/195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6/mc_q30th_jam.zip"
JAM_MIRROR="https://x901.net/quaddictedfiles/mc_q30th_jam.zip"
JAM_SHA256="195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6"

mkdir -p "${LQ_DIR}"

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

fetch_verified_zip() {
  local dest="$1"
  local expected_sha="$2"
  local primary_url="$3"
  local mirror_url="$4"
  local label="$5"

  mkdir -p "$(dirname "${dest}")"

  if [[ -f "${dest}" ]]; then
    local actual
    actual="$(sha256_of "${dest}")"
    if [[ "${actual}" == "${expected_sha}" ]]; then
      echo "${label} already present and SHA-256 verified."
      return 0
    fi
    echo "Existing ${label} hash mismatch (${actual}); re-downloading..."
  fi

  echo "Downloading ${label}..."
  if ! curl -fL --retry 3 -o "${dest}" "${primary_url}"; then
    echo "Primary URL failed for ${label}; trying mirror..."
    curl -fL --retry 3 -o "${dest}" "${mirror_url}"
  fi

  local actual
  actual="$(sha256_of "${dest}")"
  if [[ "${actual}" != "${expected_sha}" ]]; then
    echo "SHA-256 mismatch for ${label}! Expected ${expected_sha}, got ${actual}" >&2
    rm -f "${dest}"
    exit 1
  fi
  echo "Verified ${label} (SHA-256: ${actual})."
}

# 1) LibreQuake v0.10-beta base assets
if [[ ! -d "${LQ_DIR}/id1" && ! -d "${LQ_DIR}/lite/id1" && ! -f "${LQ_DIR}/pak0.pak" ]]; then
  TMP_LQ="$(mktemp -d)"
  trap 'rm -rf "${TMP_LQ}"' EXIT
  echo "Downloading LibreQuake v0.10-beta (lite.zip)..."
  curl -fL --retry 3 -o "${TMP_LQ}/lite.zip" "${LQ_URL}"
  unzip -qo "${TMP_LQ}/lite.zip" -d "${LQ_DIR}"
  rm -rf "${TMP_LQ}"
  echo "Extracted LibreQuake assets into ${LQ_DIR}."
else
  echo "LibreQuake assets already present in ${LQ_DIR}."
fi

# 2) Directly hosted map packs (Quaddicted SHA-256 mirrors)
fetch_verified_zip "${MIRRORED_ZIP}" "${MIRRORED_SHA256}" "${MIRRORED_URL}" "${MIRRORED_MIRROR}" "Quake Mirrored v1.1 (quake_mirrored_v1.1.zip)"
fetch_verified_zip "${RJ3_ZIP}" "${RJ3_SHA256}" "${RJ3_URL}" "${RJ3_MIRROR}" "MC Quake Retrojam 3 (mc_retrojam3.zip)"
fetch_verified_zip "${JAM_ZIP}" "${JAM_SHA256}" "${JAM_URL}" "${JAM_MIRROR}" "MC Quake 30th Jam (mc_q30th_jam.zip)"

echo "Asset fetch complete."
