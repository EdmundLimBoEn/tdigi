#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/AppDir/usr/bin"
cp "$root/bwrap-wrapper.sh" "$scratch/AppDir/usr/bin/bwrap"
cat > "$scratch/AppDir/usr/bin/bwrap.real" <<'CAPTURE'
#!/usr/bin/env bash
set -euo pipefail
[[ "$1" == --args ]]
mapfile -d '' -t args <&"$2"
printf '%s\n' "${args[@]}" "${@:3}"
CAPTURE
chmod +x "$scratch/AppDir/usr/bin/bwrap.real"
cd "$scratch/AppDir/usr"
printf '%s\0' --ro-bind-try '././/lib/x86_64-linux-gnu/webkit2gtk-4.1' '././/lib/x86_64-linux-gnu/webkit2gtk-4.1' --ro-bind /usr/lib /usr/lib --unshare-pid --seccomp 7 > "$scratch/args"
exec 9<"$scratch/args"
./bin/bwrap --args 9 -- '././/bin/xdg-dbus-proxy' --fd 8 > "$scratch/actual"
printf '%s\n' --ro-bind-try "$PWD/lib/x86_64-linux-gnu/webkit2gtk-4.1" "$PWD/lib/x86_64-linux-gnu/webkit2gtk-4.1" --ro-bind /usr/lib /usr/lib --unshare-pid --seccomp 7 -- "$PWD/bin/xdg-dbus-proxy" --fd 8 > "$scratch/expected"
diff -u "$scratch/expected" "$scratch/actual"
echo 'WebKit sandbox wrapper path-only translation verified'
