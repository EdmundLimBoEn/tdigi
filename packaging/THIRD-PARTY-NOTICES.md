# TDIGI desktop CI artifacts

TDIGI is GPL-3.0-or-later. The matching TDIGI source archive (including its
Cargo.lock and build scripts) is provided alongside each CI artifact. Tauri
and Wry are available under MIT or Apache-2.0; see Cargo.lock and the crate
sources for other Rust components' terms.

Linux packages require system WSJT-X (`jt9`), which is not bundled. The Arch
package uses system GTK/WebKitGTK. An AppImage also contains native runtime
libraries copied from the build host by Tauri/LinuxDeploy; the included
package and file inventories document that environment. Completing the
matching native-library notices and source inventory is a public-release gate.

Windows packages use system Evergreen WebView2 (not bundled). The Rust
webview2-com-sys crate links Microsoft's WebView2LoaderStatic.lib. Its
redistribution terms must be resolved for the public release (platform
component exception or a source-built loader). The decoder and its exact DLL
closure are extracted unmodified from the official WSJT-X 3.0.2 installer.
See the accompanying Windows decoder notice, hashes and corresponding-source
information. The full matching MSYS2 runtime source audit is still open;
these unsigned internal CI artifacts are not public releases.

Do not redistribute these artifacts as releases before those gates are
resolved. When distributing GPL components, offer corresponding source for
the entire period the binaries are offered.
