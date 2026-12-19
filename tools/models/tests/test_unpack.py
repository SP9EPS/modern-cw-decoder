"""Tests for tools/models/unpack.py that do not need pack.py (run: cd tools/models && python3 -m pytest -q).

The archives are built here with zipfile, so this file is public with unpack.py; pack.py and the tests that
need it live in test_pack_unpack.py (private).
"""

from __future__ import annotations

import hashlib
import stat
import subprocess
import sys
import warnings
import zipfile
from pathlib import Path

import pytest

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))

import unpack  # noqa: E402
from unpack import Limits, UnpackError  # noqa: E402

MODEL = "cw-v1-s-v7"
ZIP_NAME = "modern-cw-model-v7.zip"
# The values pack.py uses for its archives (fixed so that the archive does not depend on the host); the tests here
# only need archives that unpack.py accepts, so they are repeated here instead of importing pack.py.
ZIP_DATE_TIME = (1980, 1, 1, 0, 0, 0)
ZIP_FILE_MODE = 0o644


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()

def build_archive(
    path: Path,
    members: dict[str, bytes],
    *,
    manifest_text: bytes | None = None,
    attrs: dict[str, int] | None = None,
) -> tuple[Path, Path]:
    """Writes a zip with `members` plus an inner SHA256SUMS.txt and a sidecar. Returns (zip, sidecar).

    `manifest_text` overrides the inner SHA256SUMS.txt (default: correct digests of `members`);
    `attrs` sets external_attr per member name.
    """
    if manifest_text is None:
        lines = "".join(f"{sha256_bytes(data)}  {name}\n" for name, data in sorted(members.items()))
        manifest_text = lines.encode("ascii")
    path.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(path, "w") as archive:
        for name in sorted(members):
            info = zipfile.ZipInfo(name, date_time=ZIP_DATE_TIME)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = (attrs or {}).get(name, ZIP_FILE_MODE << 16)
            archive.writestr(info, members[name])
        info = zipfile.ZipInfo(unpack.SUMS_NAME, date_time=ZIP_DATE_TIME)
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = ZIP_FILE_MODE << 16
        archive.writestr(info, manifest_text)
    sidecar = path.parent / unpack.SUMS_NAME
    sidecar.write_text(f"{sha256_bytes(path.read_bytes())}  {path.name}\n", encoding="ascii")
    return path, sidecar

def small_members() -> dict[str, bytes]:
    return {
        f"{MODEL}/model.onnx": b"onnx bytes" * 100,
        f"{MODEL}/model.json": b'{"name": "x"}\n',
        "lm-v1.json": b"{}\n",
    }

def run_cli(script: str, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(TOOLS / script), *args], capture_output=True, text=True, check=False
    )


# --- unpack: refused archives -----------------------------------------------------------------


def test_tampered_inner_file_is_refused(tmp_path):
    members = small_members()
    manifest = "".join(f"{sha256_bytes(d)}  {n}\n" for n, d in sorted(members.items())).encode()
    tampered = dict(members)
    tampered[f"{MODEL}/model.onnx"] = b"evil bytes" * 100
    zip_path, sums = build_archive(tmp_path / "arc" / ZIP_NAME, tampered, manifest_text=manifest)
    dest = tmp_path / "dest"
    with pytest.raises(UnpackError, match="SHA-256 mismatch.*model.onnx"):
        unpack.unpack(zip_path, sums, dest)
    assert not dest.exists()

def test_member_not_listed_is_refused(tmp_path):
    members = small_members()
    manifest_members = {n: d for n, d in members.items() if n != "lm-v1.json"}
    manifest = "".join(f"{sha256_bytes(d)}  {n}\n" for n, d in sorted(manifest_members.items())).encode()
    zip_path, sums = build_archive(tmp_path / "arc" / ZIP_NAME, members, manifest_text=manifest)
    with pytest.raises(UnpackError, match="not listed"):
        unpack.unpack(zip_path, sums, tmp_path / "dest")

@pytest.mark.parametrize(
    "name",
    [
        "../evil.onnx",
        f"{MODEL}/../../evil.onnx",
        "/etc/evil",
        "C:/evil.onnx",
        "C:evil.onnx",
        f"{MODEL}\\model.onnx",
        f"{MODEL}//model.onnx",
        "a/b/c.onnx",
        ".hidden",
        "sub/..",
    ],
)
def test_unsafe_entry_names_are_refused(tmp_path, name):
    members = small_members()
    members[name] = b"payload"
    zip_path, sums = build_archive(tmp_path / "arc" / ZIP_NAME, members)
    dest = tmp_path / "dest"
    with pytest.raises(UnpackError):
        unpack.unpack(zip_path, sums, dest)
    assert not dest.exists()
    assert not (tmp_path / "evil.onnx").exists()

def test_unsafe_name_in_inner_manifest_is_refused(tmp_path):
    members = small_members()
    manifest = "".join(f"{sha256_bytes(d)}  {n}\n" for n, d in sorted(members.items()))
    manifest += f"{sha256_bytes(b'x')}  ../escape.onnx\n"
    zip_path, sums = build_archive(tmp_path / "arc" / ZIP_NAME, members, manifest_text=manifest.encode())
    with pytest.raises(UnpackError):
        unpack.unpack(zip_path, sums, tmp_path / "dest")

def test_symlink_entry_is_refused(tmp_path):
    members = small_members()
    link_attr = (stat.S_IFLNK | 0o777) << 16
    zip_path, sums = build_archive(
        tmp_path / "arc" / ZIP_NAME, members, attrs={f"{MODEL}/model.json": link_attr}
    )
    with pytest.raises(UnpackError, match="symbolic link"):
        unpack.unpack(zip_path, sums, tmp_path / "dest")

def test_duplicate_entry_is_refused(tmp_path):
    members = small_members()
    zip_path, sums = build_archive(tmp_path / "arc" / ZIP_NAME, members)
    with zipfile.ZipFile(zip_path, "a") as archive, warnings.catch_warnings():
        warnings.simplefilter("ignore")
        info = zipfile.ZipInfo("lm-v1.json", date_time=ZIP_DATE_TIME)
        info.external_attr = ZIP_FILE_MODE << 16
        archive.writestr(info, members["lm-v1.json"])
    sums.write_text(f"{sha256_bytes(zip_path.read_bytes())}  {ZIP_NAME}\n")
    with pytest.raises(UnpackError, match="duplicate"):
        unpack.unpack(zip_path, sums, tmp_path / "dest")


def test_case_only_duplicate_is_refused(tmp_path):
    members = small_members()
    members["LM-V1.json"] = members["lm-v1.json"]
    zip_path, sums = build_archive(tmp_path / "arc" / ZIP_NAME, members)
    with pytest.raises(UnpackError, match="differ only in case"):
        unpack.unpack(zip_path, sums, tmp_path / "dest")

def test_too_many_entries_is_refused(tmp_path):
    members = {f"f{i}.json": b"{}" for i in range(5)}
    zip_path, sums = build_archive(tmp_path / "arc" / ZIP_NAME, members)
    with pytest.raises(UnpackError, match="too many entries"):
        unpack.unpack(zip_path, sums, tmp_path / "dest", limits=Limits(max_entries=3))

def test_oversize_file_is_refused(tmp_path):
    members = small_members()  # the model file is 1100 bytes
    zip_path, sums = build_archive(tmp_path / "arc" / ZIP_NAME, members)
    dest = tmp_path / "dest"
    with pytest.raises(UnpackError, match="larger than 100 bytes"):
        unpack.unpack(zip_path, sums, dest, limits=Limits(max_file_bytes=100))
    assert not dest.exists()

def test_total_size_limit_is_refused(tmp_path):
    members = small_members()
    zip_path, sums = build_archive(tmp_path / "arc" / ZIP_NAME, members)
    # the fixture members add up to 1117 bytes
    with pytest.raises(UnpackError, match="in total"):
        unpack.unpack(zip_path, sums, tmp_path / "dest", limits=Limits(max_total_bytes=1000))

def test_limits_are_checked_while_reading(tmp_path):
    zip_path, _ = build_archive(tmp_path / "arc" / ZIP_NAME, {"big.bin": b"x" * 500})
    with zipfile.ZipFile(zip_path) as archive:
        info = archive.getinfo("big.bin")
        with pytest.raises(UnpackError, match="larger than 100 bytes"):
            unpack.stream_member(archive, info, Limits(max_file_bytes=100), 0)
        with pytest.raises(UnpackError, match="in total"):
            unpack.stream_member(archive, info, Limits(max_total_bytes=600), 200)
        digest, size = unpack.stream_member(archive, info, Limits(), 0)
        assert size == 500 and digest == sha256_bytes(b"x" * 500)

def test_cli_usage_and_missing_archive_exit_codes(tmp_path):
    assert run_cli("unpack.py", "--no-such-option").returncode == 2
    result = run_cli("unpack.py", "--archive", str(tmp_path / "missing.zip"), "--dest", str(tmp_path / "d"))
    assert result.returncode == 1
    assert "not found" in result.stderr
