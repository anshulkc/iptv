#!/bin/sh
# Uploads what the "Release (macOS)" workflow needs to sign and notarize the
# app, as GitHub Actions secrets. Run it once on the Mac that holds your
# "Developer ID Application" certificate. Nothing is printed or left on disk.
#
#   scripts/setup-mac-signing.sh [owner/repo]
#
# Before running:
#   1. Xcode > Settings > Accounts > your team > Manage Certificates > + >
#      "Developer ID Application".
#   2. https://account.apple.com > Sign-In and Security > App-Specific
#      Passwords: create one (used only to submit the app to Apple's notary).
set -eu

repo=${1:-anshulkc/iptv}

identity=$(security find-identity -v -p codesigning |
  sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1)
if [ -z "$identity" ]; then
  echo "No \"Developer ID Application\" certificate in your keychain." >&2
  echo "Create one in Xcode > Settings > Accounts > Manage Certificates > +, then run this again." >&2
  exit 1
fi
team=$(printf '%s' "$identity" | sed -n 's/.*(\([A-Z0-9]*\))$/\1/p')
echo "Using: $identity"

printf 'Apple account email: '
read -r apple_id
printf 'App-specific password (hidden): '
stty -echo; read -r apple_password; stty echo; echo
[ -n "$apple_id" ] && [ -n "$apple_password" ] || { echo "Both are required." >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
pass=$(/usr/bin/openssl rand -hex 24)

# macOS can only export every identity at once (it will ask to allow this);
# keep just the Developer ID certificate and its key.
security export -k login.keychain-db -t identities -f pkcs12 -P "$pass" -o "$tmp/all.p12"
/usr/bin/openssl pkcs12 -in "$tmp/all.p12" -passin "pass:$pass" -nodes -out "$tmp/all.pem" 2>/dev/null
awk -v want="$identity" -v dir="$tmp" '
  /^Bag Attributes/ { n++ }
  { block[n] = block[n] $0 "\n" }
  /localKeyID:/ { id[n] = $0 }
  index($0, want) { hit = n }
  END {
    wanted = id[hit]
    for (i = 1; i <= n; i++)
      if (wanted != "" && id[i] == wanted) printf "%s", block[i] > (dir "/one.pem")
  }' "$tmp/all.pem"
[ -s "$tmp/one.pem" ] || { echo "Could not find the certificate in the export." >&2; exit 1; }
/usr/bin/openssl pkcs12 -export -in "$tmp/one.pem" -name "$identity" \
  -passout "pass:$pass" -out "$tmp/one.p12"

base64 -i "$tmp/one.p12" | tr -d '\n' | gh secret set APPLE_CERTIFICATE --repo "$repo"
printf '%s' "$pass"           | gh secret set APPLE_CERTIFICATE_PASSWORD --repo "$repo"
printf '%s' "$identity"       | gh secret set APPLE_SIGNING_IDENTITY --repo "$repo"
printf '%s' "$apple_id"       | gh secret set APPLE_ID --repo "$repo"
printf '%s' "$apple_password" | gh secret set APPLE_PASSWORD --repo "$repo"
printf '%s' "$team"           | gh secret set APPLE_TEAM_ID --repo "$repo"

echo "Done. The next run of \"Release (macOS)\" on $repo will be signed and notarized."
