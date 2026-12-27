#!/usr/bin/env bash
# Builds vulkan-1.dll (Khronos' Vulkan loader, Apache-2.0) from its official source into the folder $1.
#
# Why we ship it: libmpv-2.dll does not load at all without a vulkan-1.dll, even though we draw with
# Direct3D. Windows does not include that file, graphics drivers bring it, and drivers for old cards
# (for example 5th generation Intel) do not (issue 122).
#
# Both sources are pinned by commit. The loader links the C runtime statically, so it needs nothing
# else on the user's PC. Run it with Git Bash on Windows, with Visual Studio installed.
set -euo pipefail
out=$(cd "$1" && pwd)
loader=9e9518d2cf00054a220ae1a40f4406804b420ef5  # Vulkan-Loader v1.4.363
headers=6802bb4733b63ed5efd3adb308a6c885ef180ea1 # Vulkan-Headers v1.4.363
work=$(mktemp -d)

fetch() { # repository, commit, folder
  git init -q "$3"
  git -C "$3" fetch -q --depth 1 "https://github.com/KhronosGroup/$1" "$2"
  git -C "$3" checkout -q FETCH_HEAD
}
fetch Vulkan-Headers "$headers" "$work/headers"
fetch Vulkan-Loader "$loader" "$work/loader"

cmake -S "$work/headers" -B "$work/headers-build" -A x64 -DCMAKE_INSTALL_PREFIX="$work/headers-install"
cmake --install "$work/headers-build" --config Release
cmake -S "$work/loader" -B "$work/loader-build" -A x64 -DBUILD_TESTS=OFF \
  -DVULKAN_HEADERS_INSTALL_DIR="$work/headers-install"
cmake --build "$work/loader-build" --config Release --parallel
cp "$(find "$work/loader-build" -name vulkan-1.dll | head -1)" "$out/"
