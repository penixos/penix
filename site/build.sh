#!/bin/sh
# Builds site/swarm.wasm. Needs Rust with the wasm32-unknown-unknown target.
set -eu
cd "$(dirname "$0")"
cargo build --quiet --release --target wasm32-unknown-unknown --manifest-path swarm/Cargo.toml
cp swarm/target/wasm32-unknown-unknown/release/swarm.wasm swarm.wasm
