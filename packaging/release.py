"""Build and validate the portable GitHub release assets."""

import argparse
import gzip
import hashlib
import io
from pathlib import Path
import plistlib
import re
import shutil
import stat
import struct
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile

from notices import release_packages, render


ROOT = Path(__file__).resolve().parents[1]
PRODUCT = "ApiWiz"
PACKAGE = "apiwiz"
BINARY = "awz"
ALIAS = PACKAGE
TARGETS = (
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
)
APPIMAGE_TARGET = "x86_64-unknown-linux-gnu"
INSTALLERS = ("install.ps1", "install.sh")
CHECKSUMS = "SHA256SUMS"
NOTICES = "THIRD_PARTY_NOTICES.md"
RUST_COPYRIGHT = "RUST-COPYRIGHT.html"
LICENSE_FILES = {"LICENSE", NOTICES, RUST_COPYRIGHT}
BUNDLE = f"{PRODUCT}.app"
CONTENTS = f"{BUNDLE}/Contents"
APP_EXECUTABLE = f"{CONTENTS}/MacOS/{BINARY}"
APP_ICON = f"{CONTENTS}/Resources/{PACKAGE}.icns"
INFO_PLIST = f"{CONTENTS}/Info.plist"
CODE_RESOURCES = f"{CONTENTS}/_CodeSignature/CodeResources"
DESKTOP_ID = f"io.github.batchrouter.{PACKAGE}"
DESKTOP_ENTRY = f"{DESKTOP_ID}.desktop"
DESKTOP_ICON = f"{DESKTOP_ID}.svg"


def manifest_version():
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        package = tomllib.load(manifest)["package"]
    version = package["version"]
    if package["name"] != PACKAGE or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError(f"Cargo.toml must declare {PACKAGE} and a stable MAJOR.MINOR.PATCH version")
    return version


def binary_name(target, command=BINARY):
    return f"{command}.exe" if "-windows-" in target else command


def asset_name(version, target):
    extension = "zip" if "-windows-" in target else "tar.gz"
    return f"{PACKAGE}-{version}-{target}.{extension}"


def appimage_name(version):
    return f"{PACKAGE}-{version}-{APPIMAGE_TARGET}.AppImage"


def appimage_files(version):
    return {appimage_name(version), f"{appimage_name(version)}.zsync"}


def asset_names(version):
    return {asset_name(version, target) for target in TARGETS} | appimage_files(version) | set(INSTALLERS) | {CHECKSUMS}


def archive_executable(target, command=BINARY):
    if target.endswith("-apple-darwin"):
        return f"{CONTENTS}/MacOS/{command}"
    return binary_name(target, command)


def bundle_metadata(version):
    return {
        "CFBundleName": PRODUCT,
        "CFBundleDisplayName": PRODUCT,
        "CFBundleExecutable": BINARY,
        "CFBundleIdentifier": DESKTOP_ID,
        "CFBundleIconFile": f"{PACKAGE}.icns",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "LSMinimumSystemVersion": "12.0",
        "NSHighResolutionCapable": True,
    }


def bundle_payload(executable, notices, version):
    with tempfile.TemporaryDirectory(prefix=f"{BINARY}-bundle-") as temp:
        root = Path(temp)
        binary = root / APP_EXECUTABLE
        binary.parent.mkdir(parents=True)
        alias = binary.with_name(ALIAS)
        for entry in (binary, alias):
            entry.write_bytes(executable)
            entry.chmod(0o755)
        (root / INFO_PLIST).write_bytes(plistlib.dumps(bundle_metadata(version)))
        resources = root / CONTENTS / "Resources"
        resources.mkdir()
        for name, body in notices.items():
            (resources / name).write_bytes(body)
        shutil.copyfile(ROOT / "assets" / f"{PACKAGE}.icns", root / APP_ICON)
        for entry in (alias, root / BUNDLE):
            subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", str(entry)], check=True)
        return {path.relative_to(root).as_posix(): (path.read_bytes(), stat.S_IMODE(path.stat().st_mode))
                for path in sorted((root / BUNDLE).rglob("*")) if path.is_file()}


def check_architecture(binary, target):
    if "-windows-" in target:
        if len(binary) < 64 or not binary.startswith(b"MZ"):
            raise ValueError(f"Expected a Windows executable for {target}")
        offset = struct.unpack_from("<I", binary, 60)[0]
        compatible = binary[offset:offset + 6] == b"PE\0\0\x64\x86"
    elif "-linux-" in target:
        compatible = binary.startswith(b"\x7fELF\x02\x01") and binary[18:20] == b"\x3e\x00"
    else:
        cpu = 0x0100000C if target.startswith("aarch64-") else 0x01000007
        compatible = binary.startswith(struct.pack("<II", 0xFEEDFACF, cpu))
    if not compatible:
        raise ValueError(f"Executable architecture does not match {target}")


def pack(target, binary, out):
    executable = binary.read_bytes()
    check_architecture(executable, target)
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True, cwd=ROOT).strip())
    notices = {
        "LICENSE": (ROOT / "LICENSE").read_bytes(),
        NOTICES: render(target, release_packages(target, "", False)).encode("utf-8"),
        RUST_COPYRIGHT: (sysroot / "share/doc/rust/COPYRIGHT-library.html").read_bytes(),
    }
    version = manifest_version()
    if target.endswith("-apple-darwin"):
        payload = bundle_payload(executable, notices, version)
    else:
        payload = {name: (body, 0o644) for name, body in notices.items()}
        for command in (BINARY, ALIAS):
            payload[binary_name(target, command)] = (executable, 0o755)
        if "-linux-" in target:
            payload[DESKTOP_ENTRY] = ((ROOT / "packaging" / DESKTOP_ENTRY).read_bytes(), 0o644)
            payload[DESKTOP_ICON] = ((ROOT / "docs" / "assets" / f"{PACKAGE}.svg").read_bytes(), 0o644)
    out.mkdir(parents=True, exist_ok=True)
    path = out / asset_name(version, target)
    if path.suffix == ".zip":
        with zipfile.ZipFile(path, "w") as archive:
            for name, (body, mode) in payload.items():
                member = zipfile.ZipInfo(name)
                member.create_system = 3
                member.external_attr = (stat.S_IFREG | mode) << 16
                archive.writestr(member, body, compress_type=zipfile.ZIP_DEFLATED)
    else:
        with path.open("wb") as stream, gzip.GzipFile(fileobj=stream, mode="wb", mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode="w", format=tarfile.USTAR_FORMAT) as archive:
                for name, (body, mode) in payload.items():
                    member = tarfile.TarInfo(name)
                    member.size = len(body)
                    member.mode = mode
                    archive.addfile(member, io.BytesIO(body))
    return path


def require_entries(names, expected, path):
    if set(names) != expected or len(names) != len(expected):
        raise ValueError(f"Unexpected entries in {path.name}: {names}")


def checked_contents(path, target):
    executable = archive_executable(target)
    alias = archive_executable(target, ALIAS)
    expected_names = LICENSE_FILES | {executable, alias}
    license_path = "LICENSE"
    if target.endswith("-apple-darwin"):
        expected_names = {f"{CONTENTS}/Resources/{name}" for name in LICENSE_FILES} | {executable, alias, INFO_PLIST, CODE_RESOURCES, APP_ICON}
        license_path = f"{CONTENTS}/Resources/LICENSE"
    elif "-linux-" in target:
        expected_names.update((DESKTOP_ENTRY, DESKTOP_ICON))
    if path.suffix == ".zip":
        with zipfile.ZipFile(path) as archive:
            entries = archive.infolist()
            require_entries([entry.filename for entry in entries], expected_names, path)
            if any(not stat.S_ISREG(entry.external_attr >> 16) for entry in entries):
                raise ValueError(f"Non-file entry in {path.name}")
            contents = {entry.filename: archive.read(entry) for entry in entries}
    else:
        with tarfile.open(path, "r:gz") as archive:
            entries = archive.getmembers()
            require_entries([entry.name for entry in entries], expected_names, path)
            if any(not entry.isfile() for entry in entries) or any(
                archive.getmember(name).mode != 0o755 for name in (executable, alias)
            ):
                raise ValueError(f"Invalid file type or executable mode in {path.name}")
            contents = {entry.name: archive.extractfile(entry).read() for entry in entries}
    for name in (executable, alias):
        check_architecture(contents[name], target)
    if "-apple-" not in target and contents[executable] != contents[alias]:
        raise ValueError(f"Command alias content differs in {path.name}")
    if APP_ICON in contents and contents[APP_ICON] != (ROOT / "assets" / f"{PACKAGE}.icns").read_bytes():
        raise ValueError(f"Unexpected macOS icon in {path.name}")
    if DESKTOP_ICON in contents and contents[DESKTOP_ICON] != (ROOT / "docs" / "assets" / f"{PACKAGE}.svg").read_bytes():
        raise ValueError(f"Unexpected Linux desktop icon in {path.name}")
    expected_license = (ROOT / "LICENSE").read_bytes().replace(b"\r\n", b"\n")
    if any(not body for body in contents.values()) or contents[license_path].replace(b"\r\n", b"\n") != expected_license:
        raise ValueError(f"Empty file or incorrect project license in {path.name}")
    if INFO_PLIST in contents and plistlib.loads(contents[INFO_PLIST]) != bundle_metadata(manifest_version()):
        raise ValueError(f"Unexpected app bundle metadata in {path.name}")
    return contents


def check_windows_icon(binary):
    import ctypes
    from ctypes import wintypes

    win32 = ctypes.WinDLL("kernel32", use_last_error=True)
    signatures = {
        "LoadLibraryExW": ([wintypes.LPCWSTR, wintypes.HANDLE, wintypes.DWORD], wintypes.HMODULE),
        "FindResourceW": ([wintypes.HMODULE, ctypes.c_void_p, ctypes.c_void_p], wintypes.HRSRC),
        "LoadResource": ([wintypes.HMODULE, wintypes.HRSRC], wintypes.HGLOBAL),
        "SizeofResource": ([wintypes.HMODULE, wintypes.HRSRC], wintypes.DWORD),
        "LockResource": ([wintypes.HGLOBAL], ctypes.c_void_p),
        "FreeLibrary": ([wintypes.HMODULE], wintypes.BOOL),
    }
    for name, (arguments, result) in signatures.items():
        function = getattr(win32, name)
        function.argtypes = arguments
        function.restype = result

    module = win32.LoadLibraryExW(str(binary), None, 2)  # LOAD_LIBRARY_AS_DATAFILE
    if not module:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        def resource(kind, identifier):
            entry = win32.FindResourceW(module, identifier, kind)
            if not entry:
                raise ctypes.WinError(ctypes.get_last_error())
            loaded = win32.LoadResource(module, entry)
            if not loaded:
                raise ctypes.WinError(ctypes.get_last_error())
            return ctypes.string_at(win32.LockResource(loaded), win32.SizeofResource(module, entry))

        group = resource(14, 1)  # RT_GROUP_ICON
        icon = (ROOT / "assets" / f"{PACKAGE}.ico").read_bytes()
        if group[:6] != icon[:6]:
            raise ValueError(f"{binary.name} has an unexpected icon group")
        count = struct.unpack_from("<H", icon, 4)[0]
        for index in range(count):
            record = 6 + 14 * index
            source = 6 + 16 * index
            # The resource compiler normalizes the color plane count to one.
            if (group[record:record + 4], group[record + 6:record + 12]) != (
                icon[source:source + 4], icon[source + 6:source + 12]
            ):
                raise ValueError(f"{binary.name} icon metadata differs from the product mark")
            length, offset = struct.unpack_from("<II", icon, source + 8)
            icon_id = struct.unpack_from("<H", group, record + 12)[0]
            if resource(3, icon_id) != icon[offset:offset + length]:  # RT_ICON
                raise ValueError(f"{binary.name} icon pixels differ from the product mark")
    finally:
        win32.FreeLibrary(module)


def smoke(path, target):
    contents = checked_contents(path, target)
    with tempfile.TemporaryDirectory(prefix=f"{PACKAGE}-package-") as temp:
        commands = {name: Path(temp) / archive_executable(target, name) for name in (BINARY, ALIAS)}
        for name, body in contents.items():
            entry = Path(temp) / name
            entry.parent.mkdir(parents=True, exist_ok=True)
            entry.write_bytes(body)
        for binary in commands.values():
            binary.chmod(0o755)
        if target.endswith("-apple-darwin"):
            subprocess.run(["codesign", "--verify", "--deep", "--strict", str(Path(temp) / BUNDLE)], check=True)
        elif "-linux-" in target:
            subprocess.run(["desktop-file-validate", str(Path(temp) / DESKTOP_ENTRY)], check=True)
        else:
            check_windows_icon(commands[BINARY])
        for name, binary in commands.items():
            version = subprocess.check_output([str(binary), "--version"], text=True).strip()
            if version != f"{name} {manifest_version()}":
                raise ValueError(f"Unexpected packaged binary version: {version!r}")
            for flags in (["--help"], ["desktop", "--help"], ["gui", "--help"]):
                subprocess.run([str(binary), *flags], stdout=subprocess.DEVNULL, check=True)


def sha256sum(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def checksum_manifest(digests):
    return "".join(f"{digest}  {name}\n" for name, digest in sorted(digests.items())).encode("ascii")


def assemble(dist):
    version = manifest_version()
    archives = {asset_name(version, target): target for target in TARGETS}
    files = list(dist.iterdir())
    if {path.name for path in files} != archives.keys() | appimage_files(version) or any(path.is_symlink() or not path.is_file() for path in files):
        raise ValueError("Expected exactly the four native archives, the AppImage and its .zsync file")
    for name, target in archives.items():
        checked_contents(dist / name, target)
    image = (dist / appimage_name(version)).read_bytes()
    check_architecture(image, APPIMAGE_TARGET)
    if image[8:11] != b"AI\x02":
        raise ValueError("The AppImage has no type 2 runtime")
    for name in INSTALLERS:
        shutil.copyfile(ROOT / "scripts" / name, dist / name)
    digests = {name: sha256sum(dist / name) for name in asset_names(version) - {CHECKSUMS}}
    (dist / CHECKSUMS).write_bytes(checksum_manifest(digests))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    version = commands.add_parser("version")
    version.add_argument("--tag", help="Require this release tag to match Cargo.toml")
    build = commands.add_parser("pack")
    build.add_argument("--target", required=True, choices=TARGETS)
    build.add_argument("--binary", required=True, type=Path)
    build.add_argument("--out", required=True, type=Path)
    verify = commands.add_parser("smoke")
    verify.add_argument("--target", required=True, choices=TARGETS)
    verify.add_argument("archive", type=Path)
    assemble_command = commands.add_parser("assemble")
    assemble_command.add_argument("dist", type=Path)
    args = parser.parse_args()
    if args.command == "version":
        current = manifest_version()
        if args.tag and args.tag != "v" + current:
            parser.error(f"Release tag {args.tag!r} does not match Cargo version {current}")
        print(current)
    elif args.command == "pack":
        print(pack(args.target, args.binary, args.out).as_posix())
    elif args.command == "smoke":
        smoke(args.archive, args.target)
    else:
        assemble(args.dist)


if __name__ == "__main__":
    main()
