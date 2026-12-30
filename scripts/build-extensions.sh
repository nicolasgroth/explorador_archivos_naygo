#!/usr/bin/env bash
# Naygo — compila las extensiones de ISGroth y las deja en extensions/dist/, con firma de desarrollo.
# Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
# SPDX-License-Identifier: MIT
#
# Esos paquetes solo los reconoce como propios una compilación con `extensions-dev`; las pruebas de
# naygo-ui-slint los usan. Necesita `rustup target add wasm32-unknown-unknown`.
set -euo pipefail
cd "$(dirname "$0")/../extensions"

target=target
stage=$target/stage
rm -rf "$stage"
mkdir -p dist

# pack <carpeta de la extensión> <paquete de cargo>
pack() {
    local folder=$1 package=$2
    cargo build --locked --target-dir "$target" --profile guest \
        --target wasm32-unknown-unknown -p "$package"
    mkdir -p "$stage/$package"
    cp "$folder/manifest.json" "$folder/LICENSE" "$stage/$package/"
    cp "$target/wasm32-unknown-unknown/guest/${package//-/_}.wasm" "$stage/$package/module.wasm"
    cargo run --locked --target-dir "$target" -p naygo-ext -- \
        pack "$stage/$package" "dist/$package.naygoext" --dev
}

pack obj visor-obj
