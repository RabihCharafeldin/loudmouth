#!/bin/bash
# Checks, tests and builds loudmouth.exe on Linux (or in WSL on Windows):
#
#   build/build.sh          check, test, build
#   build/build.sh --quick  check and build only
#
# Windows' own libraries come from the MinGW-w64 packages; build/kit/ is where they are put into
# the shape Blood expects. Delete that folder to have it made again.
set -euo pipefail
cd "$(dirname "$0")/.."
here="$PWD/build"
kit="$here/kit"
mingw=/usr/x86_64-w64-mingw32
export PATH="$HOME/.blood/bin:$PATH"

if ! command -v blood >/dev/null; then
    echo "Blood isn't installed. See https://github.com/anomalyco/blood#get-started" >&2
    exit 1
fi
missing=""
for t in clang lld-link llvm-ar llvm-dlltool llvm-rc; do command -v $t >/dev/null || missing="$missing $t"; done
[ -f "$mingw/lib/libkernel32.a" ] || missing="$missing mingw-w64"
if [ -n "$missing" ]; then
    echo "Missing:$missing. On Ubuntu 24.04:" >&2
    echo "  sudo apt install clang lld llvm mingw-w64" >&2
    exit 1
fi

if [ ! -f "$kit/ready" ]; then
    rm -rf "$kit"
    mkdir -p "$kit/lib" "$kit/include"
    # the import libraries, under the names Microsoft's linker uses
    for l in advapi32 avrt bcrypt comdlg32 d3d12 dcomp dwmapi dwrite dxgi dxguid gdi32 imm32 kernel32 \
        ole32 oleaut32 shell32 synchronization ucrt user32 uuid ws2_32; do
        cp "$mingw/lib/lib$l.a" "$kit/lib/$l.lib"
    done
    # maths functions of the C runtime that MinGW-w64 leaves out of its import library
    llvm-dlltool -m i386:x86-64 -d "$here/ucrtx.def" -l "$kit/lib/ucrtx.lib"
    # libraries that are asked for by name, but that nothing is needed from
    echo 'int loudmouth_nothing;' > "$kit/nothing.c"
    clang --target=x86_64-pc-windows-msvc -c "$kit/nothing.c" -o "$kit/nothing.obj"
    for l in legacy_stdio_definitions oldnames vcruntime; do llvm-ar rcs "$kit/lib/$l.lib" "$kit/nothing.obj"; done
    # our own startup code, in place of Microsoft's
    clang --target=x86_64-pc-windows-msvc -O2 -fno-stack-protector -fms-extensions -c "$here/crt0.c" -o "$kit/crt0.obj"
    llvm-ar rcs "$kit/lib/msvcrt.lib" "$kit/crt0.obj"
    printf '#pragma once\n#include_next <d3d12.h>\n#include <d3d12sdklayers.h>\n' > "$kit/include/d3d12.h"
    # Blood's own C files are compiled against the MinGW-w64 headers
    cat > "$kit/clang" <<'W'
#!/bin/bash
kit="$(cd "$(dirname "$0")" && pwd)"
args=("$@"); c=0; win=0
for a in "$@"; do case "$a" in *.c) c=1;; *windows-msvc*) win=1;; esac; done
if [ $c = 1 ] && [ $win = 1 ]; then
    for i in "${!args[@]}"; do args[$i]="${args[$i]//x86_64-pc-windows-msvc/x86_64-w64-windows-gnu}"; done
    exec /usr/bin/clang -D_UCRT -D__MSVCRT_VERSION__=0xE00 -D_WIN32_WINNT=0x0A00 -DWINVER=0x0A00 -DNTDDI_VERSION=0x0A00000C \
        -isystem "$kit/include" -isystem /usr/x86_64-w64-mingw32/include -Wno-unused-command-line-argument "${args[@]}"
fi
exec /usr/bin/clang "$@"
W
    chmod +x "$kit/clang"
    touch "$kit/ready"
fi

export LIB="$kit/lib" BLOOD_CC="$kit/clang" INCLUDE="$kit/include;/usr/share/mingw-w64/include;$mingw/include"
blood check
[ "${1:-}" = "--quick" ] || blood test --release
blood build --release --target windows-x64 -o loudmouth.exe
echo "Built $PWD/loudmouth.exe"
