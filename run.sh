#!/bin/sh
set -eu
project_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$project_dir"
./scripts/cargo build --release --locked
export XDG_CACHE_HOME="$project_dir/.cache"
export MESA_SHADER_CACHE_DIR="$project_dir/.cache/mesa"
export TMPDIR="$project_dir/.tools/tmp"
exec "$project_dir/target/release/uni-t-multimeter-dashboard" --data-dir "$project_dir" "$@"
