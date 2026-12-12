#!/usr/bin/env bash
set -euo pipefail

# 为本机 WeSlack.app 维护一张固定的自签名代码签名证书（存放在独立钥匙串，零弹窗），
# 避免每次重编采用 ad-hoc (`-`) 签名变更 CDHash 导致 macOS TCC 完全磁盘访问权限失效。

CERT_NAME="${WESLACK_CODESIGN_IDENTITY:-WeSlack Local Signer}"
KEYCHAIN_PATH="$HOME/Library/Keychains/weslack-codesign.keychain-db"

if [ -f "$KEYCHAIN_PATH" ]; then
  security unlock-keychain -p "" "$KEYCHAIN_PATH" 2>/dev/null || true
fi

if security find-identity -v -p codesigning 2>/dev/null | grep -Fq "\"$CERT_NAME\""; then
  echo "[codesign] identity already ready: $CERT_NAME"
  exit 0
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/weslack-cert-XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

cat > "$TMP_DIR/cert.cnf" <<EOF
[ req ]
distinguished_name = dn
x509_extensions = ext
prompt = no

[ dn ]
CN = $CERT_NAME
O = WeSlack Local Build

[ ext ]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
subjectKeyIdentifier = hash
EOF

/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout "$TMP_DIR/key.pem" \
  -out "$TMP_DIR/cert.pem" \
  -days 3650 \
  -config "$TMP_DIR/cert.cnf" 2>/dev/null

P12_PASS="weslack-local-import"
if ! /usr/bin/openssl pkcs12 -export -legacy \
  -out "$TMP_DIR/ident.p12" \
  -inkey "$TMP_DIR/key.pem" \
  -in "$TMP_DIR/cert.pem" \
  -name "$CERT_NAME" \
  -passout "pass:$P12_PASS" 2>/dev/null; then
  /usr/bin/openssl pkcs12 -export \
    -out "$TMP_DIR/ident.p12" \
    -inkey "$TMP_DIR/key.pem" \
    -in "$TMP_DIR/cert.pem" \
    -name "$CERT_NAME" \
    -passout "pass:$P12_PASS" 2>/dev/null
fi

if [ ! -f "$KEYCHAIN_PATH" ]; then
  security create-keychain -p "" "$KEYCHAIN_PATH"
fi
security set-keychain-settings "$KEYCHAIN_PATH"
security unlock-keychain -p "" "$KEYCHAIN_PATH"

security import "$TMP_DIR/ident.p12" \
  -k "$KEYCHAIN_PATH" \
  -P "$P12_PASS" \
  -T /usr/bin/codesign \
  -T /usr/bin/security >/dev/null

security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "" "$KEYCHAIN_PATH" >/dev/null

# 保留用户既有钥匙串列表，仅追加 weslack-codesign.keychain-db
EXISTING=()
while IFS= read -r line; do
  clean="$(echo "$line" | sed -E 's/^[[:space:]]*"([^"]+)".*$/\1/')"
  [ -n "$clean" ] && EXISTING+=("$clean")
done < <(security list-keychains -d user)

FOUND=0
for kc in "${EXISTING[@]}"; do
  if [ "$kc" = "$KEYCHAIN_PATH" ]; then
    FOUND=1
    break
  fi
done
if [ "$FOUND" -eq 0 ]; then
  EXISTING+=("$KEYCHAIN_PATH")
  security list-keychains -d user -s "${EXISTING[@]}"
fi

echo "[codesign] created identity in $KEYCHAIN_PATH: $CERT_NAME"
security find-identity -p codesigning "$KEYCHAIN_PATH" | head -5
