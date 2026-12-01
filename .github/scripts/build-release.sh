#!/usr/bin/env bash
# Build and package one native Linux release archive into dist/release/.
# Usage: build-release.sh TARGET   (run on a host of that architecture)
set -euo pipefail
export LC_ALL=C

target=${1:?usage: build-release.sh TARGET}
case $target in
  x86_64-unknown-linux-gnu) elf_machine=62 ;;
  aarch64-unknown-linux-gnu) elf_machine=183 ;;
  *) echo "unsupported target: $target" >&2; exit 2 ;;
esac

root=$(cd "$(dirname "$0")/../.." && pwd -P)
cd "$root"
cargo=${CARGO:-cargo}
rustc=${RUSTC:-rustc}
fail() { echo "error: $*" >&2; exit 1; }

# Keep the builder's directories out of the binary. Later mappings take
# precedence, so the checkout wins over a home directory that contains it.
home=$(cd ~ && pwd -P)
cargo_home=$(cd "${CARGO_HOME:-$home/.cargo}" && pwd -P)
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$home=/build/user"$'\x1f'"--remap-path-prefix=$cargo_home=/build/cargo"$'\x1f'"--remap-path-prefix=$root=/build/hc-resume" \
  "$cargo" build --release --locked

metadata=$("$cargo" metadata --locked --offline --format-version 1 --filter-platform "$target")
version=$(jq -r '.packages[] | select(.name == "hc-resume") | .version' <<<"$metadata")
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || fail "unexpected package version: $version"
binary=$(jq -r '.target_directory' <<<"$metadata")/release/hc-resume

# The path check covers this builder's home, Cargo home and checkout only.
for path in "$home" "$cargo_home" "$root"; do
  if (( ${#path} > 4 )) && grep -qaF -- "$path" "$binary"; then
    fail "binary embeds builder directory $path"
  fi
done
read -ra header <<<"$(od -An -tu1 -N20 "$binary" | tr "\n" " ")"
[[ "${header[*]:0:6}" == "127 69 76 70 2 1" ]] || fail "binary is not a little-endian ELF64"
(( header[18] + 256 * header[19] == elf_machine )) || fail "binary is not built for $target"
actual=$("$binary" --version)
[[ $actual == "hc-resume $version" ]] || fail "binary version mismatch: $actual"
"$binary" --help >/dev/null

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
stem=hc-resume-v$version-$target
stage=$work/stage/$stem
mkdir -p "$stage"

# Third-party notices for every locked crate built for this target.
# Every reviewed expression permits MIT; unicode-ident additionally requires Unicode-3.0.
reviewed=('MIT' 'MIT OR Apache-2.0' 'Apache-2.0 OR MIT' 'Unlicense OR MIT'
          'Unlicense/MIT' '(MIT OR Apache-2.0) AND Unicode-3.0'
          'Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT')
notices=$stage/THIRD-PARTY-LICENSES.txt
cat >"$notices" <<'EOF'
Third-party notices for hc-resume

These upstream components are separate from the project MIT license.
For the listed alternatives this distribution uses the MIT option,
plus Unicode-3.0 where required. All supplied license alternatives
are preserved below for reference. Build-time crates are included too.
EOF
# Lists are built before their loops: a failure inside process substitution
# would not stop the script and could leave notices incomplete.
packages=$(jq -r '
  ([.resolve.nodes[].id]) as $active
  | [.packages[] | select(.id as $id | $active | index($id)) | select(.name != "hc-resume")]
  | sort_by(.name, .version)[]
  | [.name, .version, (.license // "none"), .manifest_path] | @tsv' <<<"$metadata")
[[ -n $packages ]] || fail "no dependency crates found"
crates=0
while IFS=$'\t' read -r name crate_version expression manifest; do
  ok=
  for allowed in "${reviewed[@]}"; do [[ $expression == "$allowed" ]] && ok=1; done
  [[ -n $ok ]] || fail "review new license expression: $name: $expression"
  dir=$(dirname "$manifest")
  all_files=$(find "$dir" -type f | sort)
  files=()
  while IFS= read -r file; do
    base=${file##*/}; base=${base,,}
    case $base in license*|licence*|copying*|notice*) files+=("$file") ;; esac
  done <<<"$all_files"
  (( ${#files[@]} )) || fail "missing license text: $name"
  if [[ $expression == *Unicode-3.0* ]]; then
    found=
    for file in "${files[@]}"; do [[ ${file##*/} =~ [Uu][Nn][Ii][Cc][Oo][Dd][Ee] ]] && found=1; done
    [[ -n $found ]] || fail "missing required Unicode license text: $name"
  fi
  {
    printf '\n%s\n%s %s\nDeclared license: %s\n' "$(printf '=%.0s' {1..72})" "$name" "$crate_version" "$expression"
    for file in "${files[@]}"; do
      printf '\n--- %s ---\n' "${file#"$dir"/}"
      cat "$file"
      printf '\n'
    done
  } >>"$notices"
  crates=$((crates + 1))
done <<<"$packages"
standard=$("$rustc" --print sysroot)/share/doc/rust/COPYRIGHT-library.html
[[ -f $standard ]] || fail "Rust standard-library copyright notices are missing from the toolchain"
cp "$standard" "$stage/RUST-STANDARD-LIBRARY-LICENSES.html"
echo "Collected notices for $crates crates and Rust std."

read -r libc_name libc_version <<<"$(getconf GNU_LIBC_VERSION)"
jq -n --arg version "$version" --arg target "$target" --arg commit "$(git rev-parse HEAD)" \
  --arg libc_name "$libc_name" --arg libc_version "$libc_version" \
  '{version: $version, target: $target, commit: $commit, libc: [$libc_name, $libc_version]}' >"$stage/BUILD.json"

# Only this explicit list is released: never records, hooks or local state.
cp "$binary" "$stage/hc-resume"
cp -R LICENSE README.md README.ja.md CHANGELOG.md SECURITY.md CONTRIBUTING.md docs "$stage/"
find "$stage" -type d -exec chmod 755 {} +
find "$stage" -type f -exec chmod 644 {} +
chmod 755 "$stage/hc-resume"

out=$root/dist/release
mkdir -p "$out"
archive=$out/$stem.tar.gz
mtime=$(git log -1 --format=%ct)
tar -C "$work/stage" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$mtime" \
  -cf - "$stem" | gzip -n >"$archive"

# Smoke-test the archived executable, including its executable permission.
mkdir "$work/unpacked"
tar -xzf "$archive" -C "$work/unpacked"
[[ $("$work/unpacked/$stem/hc-resume" --version) == "$actual" ]] || fail "archived binary differs"

(cd "$out" && sha256sum "$stem.tar.gz" >"$stem.tar.gz.sha256")
echo "$archive"
echo "$archive.sha256"
