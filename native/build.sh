#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"
ARCH="$(uname -m)"
BUILD_DIR=".build"
APP="$BUILD_DIR/OrbisSpeech.app"
INSTALL_DIR="$HOME/Library/Application Support/Orbis/bin"
SDK="$(xcrun --sdk macosx --show-sdk-path)"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/fr.lproj" "$APP/Contents/Resources/en.lproj"

echo "compilation du helper de reconnaissance vocale"
swiftc \
  -O \
  -parse-as-library \
  -swift-version 5 \
  -target "${ARCH}-apple-macos27.0" \
  -sdk "$SDK" \
  speech-helper.swift \
  -o "$APP/Contents/MacOS/orbis-speech"

cp Info.plist "$APP/Contents/Info.plist"
cp Resources/fr.lproj/InfoPlist.strings "$APP/Contents/Resources/fr.lproj/InfoPlist.strings"
cp Resources/en.lproj/InfoPlist.strings "$APP/Contents/Resources/en.lproj/InfoPlist.strings"

codesign --force --sign - --timestamp=none "$APP"

mkdir -p "$INSTALL_DIR"
rm -rf "$INSTALL_DIR/OrbisSpeech.app"
cp -R "$APP" "$INSTALL_DIR/OrbisSpeech.app"
codesign --force --sign - --timestamp=none "$INSTALL_DIR/OrbisSpeech.app"

echo "helper installé: $INSTALL_DIR/OrbisSpeech.app"
