#!/bin/sh
# Compiles and runs the native C++ transition engine tests (POSIX/GNU toolchain).
# Works from any working directory; outputs go to the gitignored build/ folder.
set -eu

SOURCE_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
BUILD_DIR="$SOURCE_DIR/build"
EXE_PATH="$BUILD_DIR/engine_test"

mkdir -p "$BUILD_DIR"

"${CXX:-g++}" \
    -std=c++20 \
    -Wall -Wextra -Werror \
    -fno-exceptions -fno-rtti \
    -I "$SOURCE_DIR" \
    "$SOURCE_DIR/engine.cpp" \
    "$SOURCE_DIR/engine_test.cpp" \
    -o "$EXE_PATH"

"$EXE_PATH"
