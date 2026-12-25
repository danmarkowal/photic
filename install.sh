#!/bin/zsh
# Builds PHOTIC and installs it for the current user (macOS).
set -e
cd "${0:A:h}"
cargo xtask bundle photic --release
for kind in VST3:vst3 CLAP:clap; do
  to="$HOME/Library/Audio/Plug-Ins/${kind%%:*}"
  mkdir -p "$to"
  rm -rf "$to/PHOTIC.${kind##*:}"
  cp -R "target/bundled/PHOTIC.${kind##*:}" "$to/"
  echo "Installed $to/PHOTIC.${kind##*:}"
done
