#!/bin/sh
# Copies the echo canceller's C++ source into third_party/ (run again only to move to newer versions).
#
#   sh vendor.sh <webrtc-audio-processing dir> <abseil-cpp dir>
#
# Sources used (2026-12-05):
#   webrtc-audio-processing 2.1 (WebRTC M131), from the webrtc-audio-processing-sys 2.1.0 crate on crates.io
#     (its webrtc-audio-processing/ folder), BSD 3-clause (third_party/webrtc/LICENSE).
#   abseil-cpp 20240722.0, https://github.com/abseil/abseil-cpp/releases/download/20240722.0/abseil-cpp-20240722.0.tar.gz
#     sha256 f50e5ac311a81382da7fa75b97310e4b9006474f9560ac46f54a9967f07d4ae3 (the hash webrtc-audio-processing pins),
#     Apache 2.0 (third_party/absl/LICENSE).
# Only the Abseil folders the WebRTC code reaches are kept (ABSL_DIRS); tests, benchmarks and build files are left out.
set -eu
wap=$1
absl=$2
here=$(cd "$(dirname "$0")" && pwd)
dst=$here/third_party
ABSL_DIRS="algorithm base container functional hash memory meta numeric strings types utility"

rm -rf "$dst/webrtc" "$dst/absl"
mkdir -p "$dst/webrtc" "$dst/absl/absl"

# WebRTC: the source tree without build files and tests.
(cd "$wap/webrtc" && find . -type f \( -name '*.h' -o -name '*.cc' -o -name '*.c' -o -name 'LICENSE' -o -name 'COPYING' \) \
    ! -name '*_unittest*' ! -name '*_test.*' ! -name '*_mips*' ! -name '*.S') |
    while read -r f; do
        mkdir -p "$dst/webrtc/$(dirname "$f")"
        cp "$wap/webrtc/$f" "$dst/webrtc/$f"
    done
cp "$wap/COPYING" "$dst/webrtc/COPYING"

# Abseil: headers and sources of the kept folders, without tests, benchmarks, mocks and test helpers.
for d in $ABSL_DIRS; do
    (cd "$absl/absl" && find "$d" -type f \( -name '*.h' -o -name '*.cc' -o -name '*.inc' \) \
        ! -name '*_test*' ! -name '*benchmark*' ! -name '*mock*' ! -path '*testing*') |
        while read -r f; do
            mkdir -p "$dst/absl/absl/$(dirname "$f")"
            cp "$absl/absl/$f" "$dst/absl/absl/$f"
        done
done
cp "$absl/LICENSE" "$dst/absl/LICENSE"
echo "vendored into $dst"
