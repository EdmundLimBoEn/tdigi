"""Assert actual AppImage GUI library origins and web process sandbox."""
import os
import pathlib

def check_bundle_maps(pid, root, out):
    # Record actual GUI descendants, not just the existence of bundled libraries.
    parents = {}
    for proc in pathlib.Path("/proc").glob("[0-9]*"):
        try:
            parents[int(proc.name)] = int((proc/"stat").read_text().rsplit(")", 1)[1].split()[1])
        except (OSError, ValueError, IndexError):
            pass
    descendants = {pid}
    while True:
        added = {child for child, parent in parents.items() if parent in descendants} - descendants
        if not added:
            break
        descendants.update(added)
    mapped = set()
    commands = set()
    namespaces = []
    web_process_namespaces = []
    for child in descendants:
        proc = pathlib.Path(f"/proc/{child}")
        command = None
        try:
            command = str((proc/"exe").resolve(strict=True))
        except OSError:
            # WebKit's sandbox can make its process exe link unreadable.
            try:
                arg0 = os.fsdecode((proc/"cmdline").read_bytes().split(b"\0", 1)[0])
                path = pathlib.Path(arg0)
                if path.is_absolute():
                    command = arg0
                elif path.name in {"WebKitWebProcess", "WebKitNetworkProcess", "bwrap", "xdg-dbus-proxy"}:
                    # The relocated executable paths are relative to AppRun's usr cwd.
                    candidate = (root/"usr"/path).resolve()
                    if candidate.is_relative_to(root) and candidate.is_file():
                        command = str(candidate)
            except OSError:
                pass
        if command:
            commands.add(command)
        try:
            for field in (proc/"status").read_text().splitlines():
                if field.startswith("NSpid:"):
                    namespaces.append(f"pid {child}: {command}: {field}")
                    if command and pathlib.Path(command).name == "WebKitWebProcess":
                        web_process_namespaces.append(len(field.split()) > 2)
                    break
        except OSError:
            pass
        try:
            for line in (proc/"maps").read_text().splitlines():
                fields = line.split(maxsplit=5)
                if len(fields) == 6 and fields[5].startswith("/"):
                    mapped.add(fields[5])
        except OSError:
            pass
    (out/"library-maps.txt").write_text("\n".join(sorted(commands | mapped)) + "\n")
    (out/"process-namespaces.txt").write_text("\n".join(namespaces) + "\n")
    for component in ["libgtk-3.so", "libwebkit2gtk-4.1.so", "libjavascriptcoregtk-4.1.so"]:
        found = [pathlib.Path(path) for path in mapped if pathlib.Path(path).name.startswith(component)]
        assert found and all(path.is_relative_to(root) for path in found), (component, found)
    assert any(pathlib.Path(command).name == "WebKitWebProcess" and pathlib.Path(command).is_relative_to(root) for command in commands), commands
    assert web_process_namespaces and all(web_process_namespaces), (commands, namespaces)


