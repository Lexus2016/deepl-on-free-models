#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"

APP="build/DeepL-oFM.app"
IDENTITY="${HYMT_SIGN_IDENTITY:-}"
if [ -z "$IDENTITY" ]; then
    IDENTITY=$(security find-identity -v -p codesigning 2>/dev/null \
        | sed -n 's/.*"\(Developer ID Application: .*\)"/\1/p' | head -1)
fi
if [ -z "$IDENTITY" ]; then
    IDENTITY=$(security find-identity -v -p codesigning 2>/dev/null \
        | sed -n 's/.*"\(Apple Development: .*\)"/\1/p' | head -1)
fi
TEAM=""
if [ -n "$IDENTITY" ]; then
    # Development certificate names contain a person ID; the public certificate OU is the team.
    # Назва сертифіката розробника містить особистий код; OU відкритого сертифіката задає команду.
    TEAM=$(security find-certificate -c "$IDENTITY" -p \
        | openssl x509 -noout -subject -nameopt RFC2253 \
        | python3 -c 'import re,sys; m=re.search(r"(?:^|,)OU=([A-Z0-9]{10})(?:,|$)",sys.stdin.read()); print(m[1] if m else "")')
    if [ -z "$TEAM" ]; then
        echo "Cannot identify signing team / Не вдалося визначити команду підпису" >&2
        exit 1
    fi
fi

# Xcode archive/export embeds the profiles required by shared keychain entitlements.
# Архівування й експорт Xcode додають профілі для прав спільного сховища ключів.
echo "==> Building release with Safari / Збираємо випуск із Safari"
if [[ "$IDENTITY" == "Developer ID Application:"* ]]; then
    xcodebuild -project safari/DeepL-oFM-Safari.xcodeproj -scheme DeepL-oFM \
        -configuration Release -destination 'generic/platform=macOS' \
        -derivedDataPath build/macos-release -archivePath build/DeepL-oFM.xcarchive \
        ARCHS="$(uname -m)" ONLY_ACTIVE_ARCH=YES DEVELOPMENT_TEAM="$TEAM" \
        -allowProvisioningUpdates archive
    python3 - "$TEAM" <<'PY'
import plistlib,sys
from pathlib import Path
options = {"method": "developer-id", "teamID": sys.argv[1], "signingStyle": "automatic",
           "signingCertificate": "Developer ID Application", "destination": "export",
           "manageAppVersionAndBuildNumber": False}
Path("build/mac-export-options.plist").write_bytes(plistlib.dumps(options))
PY
    xcodebuild -exportArchive -archivePath build/DeepL-oFM.xcarchive \
        -exportOptionsPlist build/mac-export-options.plist -exportPath build/mac-distribution \
        -allowProvisioningUpdates
    SOURCE="build/mac-distribution/DeepL-oFM.app"
else
    SIGNING=(CODE_SIGNING_ALLOWED=NO)
    if [ -n "$IDENTITY" ]; then
        SIGNING=(CODE_SIGNING_ALLOWED=YES DEVELOPMENT_TEAM="$TEAM" CODE_SIGN_IDENTITY="$IDENTITY")
    fi
    xcodebuild -project safari/DeepL-oFM-Safari.xcodeproj -scheme DeepL-oFM \
        -configuration Release -destination 'generic/platform=macOS' \
        -derivedDataPath build/macos-release ARCHS="$(uname -m)" ONLY_ACTIVE_ARCH=YES \
        "${SIGNING[@]}" build
    SOURCE="build/macos-release/Build/Products/Release/DeepL-oFM.app"
fi
rm -rf "$APP"
ditto "$SOURCE" "$APP"
if [ -z "$IDENTITY" ]; then
    # CI makes a development bundle without claiming a protected team identity.
    # CI створює пакет для розробки без захищеної тотожності команди.
    python3 - <<'PY'
import plistlib
from pathlib import Path
Path("build/mac-ci-extension.plist").write_bytes(plistlib.dumps({
    "com.apple.security.app-sandbox": True, "com.apple.security.network.client": True}))
PY
    codesign --force --deep --sign - "$APP/Contents/Frameworks/Sparkle.framework"
    codesign --force --sign - --entitlements build/mac-ci-extension.plist "$APP/Contents/PlugIns/SafariExtensionMac.appex"
    codesign --force --sign - "$APP"
fi
codesign --verify --deep --strict --verbose=2 "$APP"
echo "==> Done / Готово: $APP"
