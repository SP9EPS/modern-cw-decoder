#!/usr/bin/env python3
"""Verifies and unpacks the model zip (Python standard library only; published with the public repository).

    python3 tools/models/unpack.py [--root DIR] [--version VER] [--archive FILE] [--sums FILE] [--dest DIR] [--force]

Default: models/v7/modern-cw-model-v7.zip, checked against models/v7/SHA256SUMS.txt, extracted into models/.

Order of work (nothing is written before every check has passed):
  1. SHA-256 of the zip against the sidecar SHA256SUMS.txt;
  2. structure: entry count, names (no absolute paths, drive letters, backslashes, "..", empty parts,
     more than two levels, case-insensitive duplicates), no directories, symlinks or special files;
  3. the inner SHA256SUMS.txt lists exactly the other members, no more and no less;
  4. every member is read with the size limits enforced while reading, and its SHA-256 is compared
     with the inner SHA256SUMS.txt;
  5. targets: an existing identical file is kept, an existing different file is refused unless --force;
  6. every member is written again through a temporary file and renamed into place.

LICENSE and the inner SHA256SUMS.txt are verified but not written into models/.

Exit codes: 0 ok, 1 verification or I/O error, 2 usage.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import re
import stat
import sys
import tempfile
import zipfile
import zlib
from dataclasses import dataclass
from pathlib import Path
from typing import IO, Optional

MIB = 1024 * 1024
CHUNK = 1 << 20
SUMS_NAME = "SHA256SUMS.txt"
NOT_UNPACKED = frozenset({"LICENSE", SUMS_NAME})
SEGMENT_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]*\Z")
SUMS_LINE_RE = re.compile(r"([0-9a-fA-F]{64})  (.+)\Z")
MAX_DEPTH = 2
MAX_NAME_BYTES = 255


@dataclass(frozen=True)
class Limits:
    """Size limits. The per-file value is MAX_MODEL_FILE_BYTES in crates/cw-core/src/limits.rs (256 MiB)."""

    max_entries: int = 64
    max_file_bytes: int = 256 * MIB
    max_total_bytes: int = 512 * MIB
    max_sums_bytes: int = 64 * 1024


class UnpackError(Exception):
    """A verification or I/O problem; the message is shown to the user and nothing is written."""


@dataclass(frozen=True)
class Planned:
    """One member to write: its name, target path, expected SHA-256 and the action chosen."""

    name: str
    path: Path
    digest: str
    action: str  # "write", "replace" or "skip"


def check_member_name(name: str) -> None:
    """Accepts only relative paths of at most two levels built from plain ASCII names."""
    if not name:
        raise UnpackError("empty entry name")
    if len(name.encode("utf-8", "replace")) > MAX_NAME_BYTES:
        raise UnpackError(f"entry name too long: {name[:40]!r}...")
    if "\\" in name:
        raise UnpackError(f"backslash in entry name: {name!r}")
    if ":" in name:
        raise UnpackError(f"drive letter or colon in entry name: {name!r}")
    if name.startswith("/"):
        raise UnpackError(f"absolute path in entry name: {name!r}")
    parts = name.split("/")
    if len(parts) > MAX_DEPTH:
        raise UnpackError(f"entry nested too deep: {name!r}")
    for part in parts:
        if part in ("", ".", ".."):
            raise UnpackError(f"unsafe path component in entry name: {name!r}")
        if not SEGMENT_RE.match(part):
            raise UnpackError(f"unexpected characters in entry name: {name!r}")


def check_member_info(info: zipfile.ZipInfo) -> None:
    """Rejects directories, symlinks, special files, encrypted members and unknown compression."""
    if info.is_dir() or info.external_attr & 0x10:
        raise UnpackError(f"directory entries are not allowed: {info.filename!r}")
    check_member_name(info.filename)
    mode = info.external_attr >> 16
    if mode:
        kind = stat.S_IFMT(mode)
        if kind == stat.S_IFLNK:
            raise UnpackError(f"symbolic link in archive: {info.filename!r}")
        if kind not in (0, stat.S_IFREG):
            raise UnpackError(f"not a regular file in archive: {info.filename!r}")
    if info.flag_bits & 0x1:
        raise UnpackError(f"encrypted entry: {info.filename!r}")
    if info.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
        raise UnpackError(f"unsupported compression in entry: {info.filename!r}")


def sha256_file(path: Path) -> str:
    """Returns the lowercase hex SHA-256 of a file, read in chunks."""
    digest = hashlib.sha256()
    with path.open("rb") as src:
        for chunk in iter(lambda: src.read(CHUNK), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_outer_digest(sums: Path, archive_name: str, limits: Limits) -> str:
    """Reads the sidecar file, which must hold exactly one line for the archive."""
    if sums.stat().st_size > limits.max_sums_bytes:
        raise UnpackError(f"{sums}: larger than {limits.max_sums_bytes} bytes")
    lines = [line for line in sums.read_text(encoding="ascii", errors="replace").splitlines() if line.strip()]
    if len(lines) != 1:
        raise UnpackError(f"{sums}: expected exactly one line for {archive_name}, found {len(lines)}")
    match = SUMS_LINE_RE.match(lines[0])
    if not match or match.group(2) != archive_name:
        raise UnpackError(f"{sums}: the line does not name {archive_name}")
    return match.group(1).lower()


def parse_manifest(data: bytes) -> dict[str, str]:
    """Parses the inner SHA256SUMS.txt into {member name: lowercase hex digest}."""
    try:
        text = data.decode("ascii")
    except UnicodeDecodeError as exc:
        raise UnpackError(f"{SUMS_NAME}: not ASCII text") from exc
    manifest: dict[str, str] = {}
    for number, line in enumerate(text.splitlines(), start=1):
        match = SUMS_LINE_RE.match(line)
        if not match:
            raise UnpackError(f"{SUMS_NAME} line {number}: expected '<sha256>  <path>'")
        name = match.group(2)
        check_member_name(name)
        if name in manifest:
            raise UnpackError(f"{SUMS_NAME}: {name!r} listed twice")
        manifest[name] = match.group(1).lower()
    if SUMS_NAME in manifest:
        raise UnpackError(f"{SUMS_NAME} lists itself")
    return manifest


def read_members_index(archive: zipfile.ZipFile, limits: Limits) -> dict[str, zipfile.ZipInfo]:
    """Checks every header (count, names, modes, duplicates, declared sizes) and returns {name: info}."""
    infos = archive.infolist()
    if len(infos) > limits.max_entries:
        raise UnpackError(f"too many entries: {len(infos)} (limit {limits.max_entries})")
    index: dict[str, zipfile.ZipInfo] = {}
    folded: set[str] = set()
    declared_total = 0
    for info in infos:
        check_member_info(info)
        if info.filename in index:
            raise UnpackError(f"duplicate entry: {info.filename!r}")
        if info.filename.casefold() in folded:
            raise UnpackError(f"entries differ only in case: {info.filename!r}")
        if info.file_size > limits.max_file_bytes:
            raise UnpackError(f"{info.filename!r} is larger than {limits.max_file_bytes} bytes (limit)")
        declared_total += info.file_size
        if declared_total > limits.max_total_bytes:
            raise UnpackError(f"archive larger than {limits.max_total_bytes} bytes in total (limit)")
        index[info.filename] = info
        folded.add(info.filename.casefold())
    return index


def stream_member(
    archive: zipfile.ZipFile,
    info: zipfile.ZipInfo,
    limits: Limits,
    used_before: int,
    out: Optional[IO[bytes]] = None,
) -> tuple[str, int]:
    """Reads one member in chunks, enforcing the per-file and total limits on the real bytes.

    Returns (SHA-256 hex digest, bytes read). Writes the bytes to `out` when given.
    """
    digest = hashlib.sha256()
    size = 0
    try:
        with archive.open(info) as src:
            while True:
                chunk = src.read(CHUNK)
                if not chunk:
                    break
                size += len(chunk)
                if size > limits.max_file_bytes:
                    raise UnpackError(f"{info.filename!r} is larger than {limits.max_file_bytes} bytes (limit)")
                if used_before + size > limits.max_total_bytes:
                    raise UnpackError(f"archive larger than {limits.max_total_bytes} bytes in total (limit)")
                digest.update(chunk)
                if out is not None:
                    out.write(chunk)
    except (zipfile.BadZipFile, zipfile.LargeZipFile, NotImplementedError, RuntimeError, EOFError, OSError, zlib.error) as exc:
        raise UnpackError(f"cannot read {info.filename!r} from the archive: {exc}") from exc
    return digest.hexdigest(), size


def verify_members(
    archive: zipfile.ZipFile, index: dict[str, zipfile.ZipInfo], manifest: dict[str, str], limits: Limits
) -> None:
    """Checks that the members match the inner manifest exactly and that every digest matches."""
    members = {name for name in index if name != SUMS_NAME}
    extra = sorted(members - set(manifest))
    if extra:
        raise UnpackError("not listed in " + SUMS_NAME + ": " + ", ".join(repr(n) for n in extra))
    missing = sorted(set(manifest) - members)
    if missing:
        raise UnpackError("listed in " + SUMS_NAME + " but missing from the archive: " + ", ".join(repr(n) for n in missing))
    used = 0
    for name in sorted(manifest):
        digest, size = stream_member(archive, index[name], limits, used)
        used += size
        if digest != manifest[name]:
            raise UnpackError(f"SHA-256 mismatch for {name!r} (archive is damaged or was changed)")


def check_target(dest: Path, path: Path) -> None:
    """Refuses symlinks on the way to the target and non-regular files at the target."""
    current = dest
    for part in path.relative_to(dest).parts:
        current = current / part
        if current.is_symlink():
            raise UnpackError(f"{current}: symbolic link in the destination, refusing to write through it")
    if path.exists() and not path.is_file():
        raise UnpackError(f"{path}: exists and is not a regular file")


def plan_writes(
    manifest: dict[str, str], dest: Path, force: bool
) -> list[Planned]:
    """Decides for every member what to do, and refuses before anything is written."""
    plan: list[Planned] = []
    for name in sorted(manifest):
        if name in NOT_UNPACKED:
            continue
        path = dest.joinpath(*name.split("/"))
        check_target(dest, path)
        if not path.exists():
            action = "write"
        elif sha256_file(path) == manifest[name]:
            action = "skip"
        elif force:
            action = "replace"
        else:
            raise UnpackError(f"{path} exists and differs from the archive (use --force to replace it)")
        plan.append(Planned(name, path, manifest[name], action))
    return plan


def write_members(archive: zipfile.ZipFile, index: dict[str, zipfile.ZipInfo], plan: list[Planned], limits: Limits) -> None:
    """Writes every planned member through a temporary file in the target directory, then renames it."""
    used = 0
    for item in plan:
        if item.action == "skip":
            continue
        item.path.parent.mkdir(parents=True, exist_ok=True)
        fd, tmp_name = tempfile.mkstemp(dir=item.path.parent, prefix="." + item.path.name + ".", suffix=".tmp")
        tmp = Path(tmp_name)
        try:
            with os.fdopen(fd, "wb") as out:
                digest, size = stream_member(archive, index[item.name], limits, used, out)
                out.flush()
                os.fsync(out.fileno())
            if digest != item.digest:
                raise UnpackError(f"SHA-256 mismatch for {item.name!r} while writing")
            used += size
            os.chmod(tmp, 0o644)
            os.replace(tmp, item.path)
        finally:
            if tmp.exists():
                tmp.unlink()


def unpack(
    archive_path: Path,
    sums_path: Path,
    dest: Path,
    *,
    force: bool = False,
    limits: Limits = Limits(),
) -> dict[str, int]:
    """Verifies the archive and extracts it into `dest`. Returns counts of written, replaced and kept files."""
    if not archive_path.is_file():
        raise UnpackError(f"archive not found: {archive_path}")
    if not sums_path.is_file():
        raise UnpackError(f"checksum file not found: {sums_path}")
    if archive_path.stat().st_size > limits.max_total_bytes:
        raise UnpackError(f"{archive_path}: larger than {limits.max_total_bytes} bytes (limit)")

    expected = read_outer_digest(sums_path, archive_path.name, limits)
    if sha256_file(archive_path) != expected:
        raise UnpackError(f"SHA-256 of {archive_path} does not match {sums_path}")

    try:
        archive = zipfile.ZipFile(archive_path)
    except (zipfile.BadZipFile, OSError) as exc:
        raise UnpackError(f"not a readable zip archive: {exc}") from exc
    with archive:
        index = read_members_index(archive, limits)
        if SUMS_NAME not in index:
            raise UnpackError(f"archive has no {SUMS_NAME}")
        if index[SUMS_NAME].file_size > limits.max_sums_bytes:
            raise UnpackError(f"{SUMS_NAME} in the archive is larger than {limits.max_sums_bytes} bytes")
        manifest = parse_manifest(read_manifest_bytes(archive, index[SUMS_NAME], limits))
        verify_members(archive, index, manifest, limits)
        plan = plan_writes(manifest, dest, force)
        write_members(archive, index, plan, limits)

    counts = {"written": 0, "replaced": 0, "kept": 0}
    for item in plan:
        if item.action == "write":
            counts["written"] += 1
        elif item.action == "replace":
            counts["replaced"] += 1
        else:
            counts["kept"] += 1
    return counts


def read_manifest_bytes(archive: zipfile.ZipFile, info: zipfile.ZipInfo, limits: Limits) -> bytes:
    """Reads the inner manifest in full, within the size limit."""
    buffer = bytearray()
    try:
        with archive.open(info) as src:
            while True:
                chunk = src.read(CHUNK)
                if not chunk:
                    break
                buffer.extend(chunk)
                if len(buffer) > limits.max_sums_bytes:
                    raise UnpackError(f"{SUMS_NAME} in the archive is larger than {limits.max_sums_bytes} bytes")
    except (zipfile.BadZipFile, NotImplementedError, RuntimeError, EOFError, OSError, zlib.error) as exc:
        raise UnpackError(f"cannot read {SUMS_NAME} from the archive: {exc}") from exc
    return bytes(buffer)


def main(argv: list[str] | None = None) -> int:
    """Command line entry point."""
    parser = argparse.ArgumentParser(description="Verify and unpack the model zip into models/.")
    parser.add_argument("--root", type=Path, default=None, help="repository root (default: this checkout)")
    parser.add_argument("--version", default="v7", help="release version (default: v7)")
    parser.add_argument("--archive", type=Path, default=None, help="zip file (default: <root>/models/<version>/modern-cw-model-<version>.zip)")
    parser.add_argument("--sums", type=Path, default=None, help="sidecar checksum file (default: SHA256SUMS.txt next to the zip)")
    parser.add_argument("--dest", type=Path, default=None, help="destination directory (default: <root>/models)")
    parser.add_argument("--force", action="store_true", help="replace existing files that differ from the archive")
    args = parser.parse_args(argv)

    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", args.version):
        print(f"unpack: usage: invalid version {args.version!r}", file=sys.stderr)
        return 2
    root = (args.root or Path(__file__).resolve().parents[2]).resolve()
    archive = (args.archive or root / "models" / args.version / f"modern-cw-model-{args.version}.zip").resolve()
    sums = (args.sums or archive.parent / SUMS_NAME).resolve()
    dest = (args.dest or root / "models").resolve()
    try:
        counts = unpack(archive, sums, dest, force=args.force)
    except UnpackError as exc:
        print(f"unpack: error: {exc}", file=sys.stderr)
        return 1
    except OSError as exc:
        print(f"unpack: error: {exc}", file=sys.stderr)
        return 1
    print(
        f"unpacked {archive.name} into {dest}: "
        f"{counts['written']} written, {counts['replaced']} replaced, {counts['kept']} already identical"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
