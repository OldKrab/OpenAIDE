#!/usr/bin/env bash
# Use the same NDK and target when warming dependencies and building the Termux runtime.
set -euo pipefail

sdkmanager 'ndk;27.2.12479018'
toolchain="$ANDROID_HOME/ndk/27.2.12479018/toolchains/llvm/prebuilt/linux-x86_64/bin"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$toolchain/aarch64-linux-android26-clang"
export CC_aarch64_linux_android="$toolchain/aarch64-linux-android26-clang"
export AR_aarch64_linux_android="$toolchain/llvm-ar"
cargo build --locked --release -p openaide-app-server --target aarch64-linux-android
