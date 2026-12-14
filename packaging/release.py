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
BINARY = "apiwiz"
TARGETS = (
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
)
INSTALLERS = ("install.ps1", "install.sh")
CHECKSUMS = "SHA256SUMS"
NOTICES = "THIRD_PARTY_NOTICES.md"
RUST_COPYRIGHT = "RUST-COPYRIGHT.html"
LICENSE_FILES = {"LICENSE", NOTICES, RUST_COPYRIGHT}
BUNDLE = f"{PRODUCT}.app"
CONTENTS = f"{BUNDLE}/Contents"
APP_EXECUTABLE = f"{CONTENTS}/MacOS/{BINARY}"
INFO_PLIST = f"{CONTENTS}/Info.plist"
CODE_RESOURCES = f"{CONTENTS}/_CodeSignature/CodeResources"
DESKTOP_ENTRY = f"io.github.batchrouter.{BINARY}.desktop"


def manifest_version():
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        package = tomllib.load(manifest)["package"]
    version = package["version"]
    if package["name"] != BINARY or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError(f"Cargo.toml must declare {BINARY} and a stable MAJOR.MINOR.PATCH version")
    return version


def binary_name(target):
    return f"{BINARY}.exe" if "-windows-" in target else BINARY


def asset_name(version, target):
    extension = "zip" if "-windows-" in target else "tar.gz"
    return f"{BINARY}-{version}-{target}.{extension}"


def asset_names(version):
    return {asset_name(version, target) for target in TARGETS} | set(INSTALLERS) | {CHECKSUMS}


def archive_executable(target):
    return APP_EXECUTABLE if target.endswith("-apple-darwin") else binary_name(target)


def bundle_metadata(version):
    return {
        "CFBundleName": PRODUCT,
        "CFBundleDisplayName": PRODUCT,
        "CFBundleExecutable": BINARY,
        "CFBundleIdentifier": f"io.github.batchrouter.{BINARY}",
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
        binary.write_bytes(executable)
        binary.chmod(0o755)
        (root / INFO_PLIST).write_bytes(plistlib.dumps(bundle_metadata(version)))
        resources = root / CONTENTS / "Resources"
        resources.mkdir()
        for name, body in notices.items():
            (resources / name).write_bytes(body)
        subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", str(root / BUNDLE)], check=True)
        return {path.relative_to(root).as_posix(): (path.read_bytes(), 0o755 if path == binary else 0o644)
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
        payload[binary_name(target)] = (executable, 0o755)
        if "-linux-" in target:
            payload[DESKTOP_ENTRY] = ((ROOT / "packaging" / DESKTOP_ENTRY).read_bytes(), 0o644)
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
    expected_names = LICENSE_FILES | {executable}
    license_path = "LICENSE"
    if target.endswith("-apple-darwin"):
        expected_names = {f"{CONTENTS}/Resources/{name}" for name in LICENSE_FILES} | {executable, INFO_PLIST, CODE_RESOURCES}
        license_path = f"{CONTENTS}/Resources/LICENSE"
    elif "-linux-" in target:
        expected_names.add(DESKTOP_ENTRY)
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
            if any(not entry.isfile() for entry in entries) or archive.getmember(executable).mode != 0o755:
                raise ValueError(f"Invalid file type or executable mode in {path.name}")
            contents = {entry.name: archive.extractfile(entry).read() for entry in entries}
    check_architecture(contents[executable], target)
    expected_license = (ROOT / "LICENSE").read_bytes().replace(b"\r\n", b"\n")
    if any(not body for body in contents.values()) or contents[license_path].replace(b"\r\n", b"\n") != expected_license:
        raise ValueError(f"Empty file or incorrect project license in {path.name}")
    if INFO_PLIST in contents and plistlib.loads(contents[INFO_PLIST]) != bundle_metadata(manifest_version()):
        raise ValueError(f"Unexpected app bundle metadata in {path.name}")
    return contents


def smoke(path, target):
    executable = archive_executable(target)
    contents = checked_contents(path, target)
    with tempfile.TemporaryDirectory(prefix=f"{BINARY}-package-") as temp:
        binary = Path(temp) / executable
        for name, body in contents.items():
            entry = Path(temp) / name
            entry.parent.mkdir(parents=True, exist_ok=True)
            entry.write_bytes(body)
        binary.chmod(0o755)
        if target.endswith("-apple-darwin"):
            subprocess.run(["codesign", "--verify", "--deep", "--strict", str(Path(temp) / BUNDLE)], check=True)
        elif "-linux-" in target:
            subprocess.run(["desktop-file-validate", str(Path(temp) / DESKTOP_ENTRY)], check=True)
        version = subprocess.check_output([str(binary), "--version"], text=True).strip()
        if version != f"{BINARY} {manifest_version()}":
            raise ValueError(f"Unexpected packaged binary version: {version!r}")
        subprocess.run([str(binary), "--help"], stdout=subprocess.DEVNULL, check=True)


def sha256sum(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def checksum_manifest(digests):
    return "".join(f"{digest}  {name}\n" for name, digest in sorted(digests.items())).encode("ascii")


def assemble(dist):
    version = manifest_version()
    archives = {asset_name(version, target): target for target in TARGETS}
    files = list(dist.iterdir())
    if {path.name for path in files} != archives.keys() or any(path.is_symlink() or not path.is_file() for path in files):
        raise ValueError("Expected exactly the four native archives")
    for name, target in archives.items():
        checked_contents(dist / name, target)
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
