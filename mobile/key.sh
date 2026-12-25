#!/bin/bash
# Makes the key that this app's Android builds are signed with, once and for good: a phone takes an update only
# when it has the same key as the app that is there. Run it on your own computer, where `gh` is signed in:
#   bash mobile/key.sh
# The key and its password stay in one folder of yours. GitHub gets both as secrets, which its builds can use
# and nobody can read again. Nothing of it is shown here. Run again, it only gives GitHub the same key anew.
set -euo pipefail
umask 077
repo=codingD4vy/readest-native
home=${READEST_KEY:-$HOME/.local/share/readest-key}
key=$home/readest.keystore word=$home/password
for need in keytool openssl gh; do command -v $need >/dev/null || { echo "This needs $need. On Arch or CachyOS: sudo pacman -S --needed jdk-openjdk openssl github-cli" >&2; exit 1; }; done
gh auth status >/dev/null 2>&1 || { echo "Sign in to GitHub first: gh auth login" >&2; exit 1; }

if [ ! -s "$key" ]; then
    mkdir -p "$home"
    openssl rand -hex 24 | tr -d '\n' >"$word"
    # Whole or not at all.
    rm -f "$key.part"
    keytool -genkeypair -keystore "$key.part" -storetype PKCS12 -storepass:file "$word" -alias readest -keyalg RSA -keysize 4096 -validity 20000 -dname "CN=Readest Native" >/dev/null 2>&1
    mv "$key.part" "$key"
    echo "Made a new key."
fi
base64 <"$key" | tr -d '\n' | gh secret set ANDROID_KEY -R "$repo" >/dev/null
gh secret set ANDROID_KEY_PASS -R "$repo" <"$word" >/dev/null
echo "GitHub signs the app with it from now on."
echo "Keep a copy of this folder somewhere safe, on a USB stick or in your password manager: $home"
echo "Without it the app on your phone can't be updated, only removed and installed anew."
