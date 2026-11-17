#!/bin/sh
# Verifica que el backend compile para Windows desde macOS/Linux:
#   cargo check --target x86_64-pc-windows-msvc
#
# tauri-build incrusta el ícono en el .exe con `llvm-rc`, que no viene en macOS.
# Para `cargo check` (no enlaza) basta un llvm-rc falso que cree un archivo vacío.
# Si hay un llvm-rc real en el PATH, se usa ese. NO sirve para compilar el
# instalador de Windows: eso se hace en Windows.
set -eu

cd "$(dirname "$0")/../src-tauri"
rustup target add x86_64-pc-windows-msvc >/dev/null 2>&1 || true

if ! command -v llvm-rc >/dev/null 2>&1; then
  stub_dir="target/llvm-rc-stub"
  mkdir -p "$stub_dir"
  cat > "$stub_dir/llvm-rc" <<'STUB'
#!/bin/sh
case "$*" in *"/?"*) echo "OVERVIEW: Resource Converter"; echo "  /no-preprocess"; exit 0;; esac
prev=""; for a in "$@"; do if [ "$prev" = "/fo" ]; then : > "$a"; fi; prev="$a"; done
exit 0
STUB
  chmod +x "$stub_dir/llvm-rc"
  PATH="$(pwd)/$stub_dir:$PATH"
  export PATH
fi

exec cargo check --target x86_64-pc-windows-msvc "$@"
