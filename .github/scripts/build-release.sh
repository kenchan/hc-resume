#!/usr/bin/env bash
# Build and package one native Linux or macOS release archive into dist/release/.
# Usage: build-release.sh TARGET   (run on a host of that OS and architecture)
# Needs bash, jq and GNU tar (`gtar` on macOS, or TAR=/path/to/gnu-tar).
set -euo pipefail
export LC_ALL=C

target=${1:?usage: build-release.sh TARGET}
# The machine field of the executable header: ELF e_machine, Mach-O cputype.
case $target in
  x86_64-unknown-linux-gnu) format=elf machine=62 ;;
  aarch64-unknown-linux-gnu) format=elf machine=183 ;;
  x86_64-apple-darwin) format=macho machine=$((0x01000007)) ;;
  aarch64-apple-darwin) format=macho machine=$((0x0100000c)) ;;
  *) echo "unsupported target: $target" >&2; exit 2 ;;
esac

root=$(cd "$(dirname "$0")/../.." && pwd -P)
cd "$root"
cargo=${CARGO:-cargo}
rustc=${RUSTC:-rustc}
fail() { echo "error: $*" >&2; exit 1; }
host=$("$rustc" -vV | sed -n 's/^host: //p')
[[ $host == "$target" ]] || fail "this host builds $host, not $target"
# bsdtar has no --sort or --mtime, which the reproducible archive needs.
tar=${TAR:-$(command -v gtar || command -v tar)}
"$tar" --version 2>/dev/null | grep -q 'GNU tar' || fail "GNU tar is required (set TAR)"
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

# Keep the builder's directories out of the binary. Later mappings take
# precedence, so the checkout wins over a home directory that contains it.
home=$(cd ~ && pwd -P)
# Cargo creates its home on first use; some runner images only name it.
mkdir -p "${CARGO_HOME:-$home/.cargo}"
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
if [[ $format == elf ]]; then
  [[ "${header[*]:0:6}" == "127 69 76 70 2 1" ]] || fail "binary is not a little-endian ELF64"
  (( header[18] + 256 * header[19] == machine )) || fail "binary is not built for $target"
else
  # MH_MAGIC_64 in little-endian order; a universal (fat) binary fails here.
  [[ "${header[*]:0:4}" == "207 250 237 254" ]] || fail "binary is not a thin little-endian Mach-O 64"
  (( header[4] + 256 * header[5] + 65536 * header[6] + 16777216 * header[7] == machine )) \
    || fail "binary is not built for $target"
fi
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
    base=$(tr '[:upper:]' '[:lower:]' <<<"${file##*/}")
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

# Where the binary runs is bounded by the build host's C library (Linux) or
# by the minimum macOS version written into the binary.
build=(--arg version "$version" --arg target "$target" --arg commit "$(git rev-parse HEAD)")
if [[ $format == elf ]]; then
  read -r libc_name libc_version <<<"$(getconf GNU_LIBC_VERSION)"
  jq -n "${build[@]}" --arg libc_name "$libc_name" --arg libc_version "$libc_version" \
    '{version: $version, target: $target, commit: $commit, libc: [$libc_name, $libc_version]}' >"$stage/BUILD.json"
else
  # ARM64 records it as LC_BUILD_VERSION minos; x86_64, whose default is
  # 10.12, as LC_VERSION_MIN_MACOSX version.
  minimum=$(otool -l "$binary" | awk '
    $1 == "cmd" { cmd = $2 }
    cmd == "LC_BUILD_VERSION" && $1 == "minos" { print $2; exit }
    cmd == "LC_VERSION_MIN_MACOSX" && $1 == "version" { print $2; exit }')
  [[ $minimum =~ ^[0-9]+(\.[0-9]+)*$ ]] || fail "binary records no minimum macOS version"
  jq -n "${build[@]}" --arg host "$(sw_vers -productVersion)" --arg minimum "$minimum" \
    '{version: $version, target: $target, commit: $commit, macos: {build_host: $host, minimum: $minimum}}' >"$stage/BUILD.json"
fi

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
"$tar" -C "$work/stage" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$mtime" \
  -cf - "$stem" | gzip -n >"$archive"

# Smoke-test the archived executable, including its executable permission.
mkdir "$work/unpacked"
"$tar" -xzf "$archive" -C "$work/unpacked"
[[ $("$work/unpacked/$stem/hc-resume" --version) == "$actual" ]] || fail "archived binary differs"

(cd "$out" && sha256 "$stem.tar.gz" >"$stem.tar.gz.sha256")
echo "$archive"
echo "$archive.sha256"
