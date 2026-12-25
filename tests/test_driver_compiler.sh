#!/usr/bin/env bash
# Exercise the external-module make invocation without installing a driver.
set -euo pipefail
driver=$(cd "$(dirname "$0")/../driver" && pwd)
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
dkms_tree="$root/dkms"
module=hp-omen-extra
module_version=test
build="$dkms_tree/$module/$module_version/build"
mkdir -p "$build"
cp "$driver/Makefile" "$driver/dkms.conf" "$build/"
source "$build/dkms.conf"

for compiler in GCC CLANG; do
    kernel_source_dir="$root/$compiler"
    mkdir "$kernel_source_dir"
    printf 'CONFIG_CC_IS_%s=y\n' "$compiler" > "$kernel_source_dir/.config"
    printf 'modules:\n\t@test "$(LLVM)" = "$(expected)"\n' > "$kernel_source_dir/Makefile"
    if [[ "$compiler" == GCC ]]; then
        export LLVM=1 expected=''
    else
        export LLVM='' expected=1
    fi
    make -C "$build" KDIR="$kernel_source_dir" modules
    # DKMS also supplies KERNELRELEASE and can append its own LLVM setting.
    eval "${MAKE[0]} KERNELRELEASE=test LLVM=\"\$LLVM\""
done
