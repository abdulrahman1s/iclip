#!/usr/bin/env bash
# pack.sh: put the program for this kind of processor, which needs no libraries,
# into out/, with its checksum.
set -euo pipefail
cd "$(dirname "$0")/../.."

folder=iclip-$(uname -m)-unknown-linux-musl
mkdir -p out
rm -rf "out/$folder"
nix build .#static --print-build-logs --no-update-lock-file --out-link out/result
mkdir "out/$folder"
install -m 755 out/result/bin/iclip "out/$folder/"
install -m 644 LICENSE README.md "out/$folder/"
install -m 644 vendor/idevice/LICENSE.txt "out/$folder/LICENSE-idevice.txt"
install -m 644 licenses/*.txt "out/$folder/"
rm out/result
"out/$folder/iclip" --version

cd out
tar -czf "$folder.tar.gz" --owner=0 --group=0 "$folder"
rm -r "$folder"
sha256sum "$folder.tar.gz" > "$folder.tar.gz.sha256"
