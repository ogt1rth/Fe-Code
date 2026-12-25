#!/bin/sh
set -eu
cd "$(dirname "$0")"
exec cargo run --quiet --locked -p fe-code --bin fe-code -- "${1:---demo}"
