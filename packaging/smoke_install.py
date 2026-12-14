"""Exercise the native installer against local copies of the release downloads."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from release import APP_EXECUTABLE, BINARY, CHECKSUMS, PRODUCT, ROOT, TARGETS, archive_executable, binary_name, checked_contents, checksum_manifest, manifest_version, sha256sum


SHELL_DOWNLOAD = """#!/bin/sh
set -eu
while [ "$1" != --output ]; do shift; done
shift
case "$2" in
    "$WIZ_RELEASE_URL/"*) cp "$WIZ_RELEASE_FILES/${2##*/}" "$1" ;;
    *) exit 2 ;;
esac
"""

POWERSHELL_DOWNLOAD = r"""
$ErrorActionPreference = 'Stop'
function curl.exe {
    $location = $args[-1]
    if (!$location.StartsWith($env:WIZ_RELEASE_URL + '/')) { throw "Unexpected URL $location" }
    $name = ([uri] $location).Segments[-1]
    Copy-Item -LiteralPath (Join-Path $env:WIZ_RELEASE_FILES $name) -Destination $args[-2]
    $global:LASTEXITCODE = 0
}
& $env:WIZ_INSTALLER $env:WIZ_TAG
$shortcutPath = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\$env:WIZ_PRODUCT.lnk"
if (!(Test-Path -LiteralPath $shortcutPath -PathType Leaf)) { throw "Missing Start Menu shortcut $shortcutPath" }
$shell = New-Object -ComObject WScript.Shell
[IO.File]::WriteAllText($env:WIZ_SHORTCUT_TARGET, $shell.CreateShortcut($shortcutPath).TargetPath)
"""


def smoke_install(archive, target):
    executable = binary_name(target)
    expected = checked_contents(archive, target)[archive_executable(target)]
    tag = "v" + manifest_version()
    with tempfile.TemporaryDirectory(prefix=f"{BINARY}-installer-") as temp:
        work = Path(temp)
        downloads = work / "release files"
        downloads.mkdir()
        local_archive = downloads / archive.name
        shutil.copyfile(archive, local_archive)
        sums = downloads / CHECKSUMS
        sums.write_bytes(checksum_manifest({archive.name: sha256sum(local_archive)}))
        env = os.environ | {
            "WIZ_RELEASE_URL": f"https://github.com/BatchRouter/{PRODUCT}/releases/download/{tag}",
            "WIZ_RELEASE_FILES": str(downloads),
        }
        if "-windows-" in target:
            profile = work / "user data"
            wrapper = work / "download.ps1"
            wrapper.write_text(POWERSHELL_DOWNLOAD, encoding="ascii")
            installed = profile / PRODUCT / executable
            env.update({
                "LOCALAPPDATA": str(profile), "APPDATA": str(work / "app data"), "WIZ_PRODUCT": PRODUCT,
                "WIZ_INSTALLER": str(ROOT / "scripts/install.ps1"), "WIZ_TAG": tag,
                "WIZ_SHORTCUT_TARGET": str(work / "shortcut-target.txt"),
            })
            command = ["powershell", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(wrapper)]
        else:
            stub = work / "curl"
            stub.write_text(SHELL_DOWNLOAD, encoding="ascii")
            stub.chmod(0o755)
            bin_dir = work / "user bin"
            env.update({"PATH": f"{work}{os.pathsep}{os.environ['PATH']}", "HOME": str(work), "XDG_BIN_HOME": str(bin_dir)})
            command = ["sh", str(ROOT / "scripts/install.sh"), tag]
            installed = bin_dir / executable

        def install():
            subprocess.run(command, env=env, check=True)
            if "-windows-" in target:
                # WScript expands short names such as RUNNER~1 on hosted runners.
                target_file = Path(env["WIZ_SHORTCUT_TARGET"])
                resolved = Path(target_file.read_text(encoding="utf-8-sig"))
                target_file.unlink()
                if not resolved.is_absolute() or not resolved.samefile(installed):
                    raise ValueError(f"Incorrect Start Menu shortcut target: {resolved}")

        install()
        if installed.read_bytes() != expected:
            raise ValueError("Fresh installation did not install the verified executable")
        if target.endswith("-apple-darwin") and (
            not installed.is_symlink() or installed.resolve() != (work / "Applications" / APP_EXECUTABLE).resolve()
        ):
            raise ValueError("The terminal command does not resolve to the installed macOS app")
        installed.write_bytes(b"old version")
        install()
        if installed.read_bytes() != expected:
            raise ValueError("An upgrade did not replace the existing executable")

        local_archive.write_bytes(b"corrupt download")
        result = subprocess.run(command, env=env, capture_output=True, text=True)
        if result.returncode == 0 or f"Checksum mismatch for {archive.name}" not in result.stderr:
            raise ValueError(f"Expected a checksum failure, got {result.returncode} with {result.stderr!r}")
        if installed.read_bytes() != expected:
            raise ValueError("A failed upgrade changed the installed executable")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True, choices=TARGETS)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    smoke_install(args.archive, args.target)
