#!/usr/bin/env python3
"""Updating the callsign book (`MASTER.SCP`) from the Super Check Partial site.

    python3 tools/scp/update.py fetch --name MASTER.SCP --out data/scp/MASTER.SCP [--state FILE] [--force]
    python3 tools/scp/update.py fetch --url URL --out FILE [--state FILE] [--force]

`fetch` downloads one file the way the SCP developer page asks for: a User-Agent naming this program, a conditional GET
(If-None-Match with the saved ETag, If-Modified-Since with the saved Last-Modified), 304 = keep the cached copy, and at
most one check per 24 hours unless --force. With --name the file is discovered through the file list
(`/api/v1/files`: a JSON array of {name, size, etag, modified}); an unchanged list ETag means no download at all, and a
downloaded file must have the listed size. The list has no URL field, so the file is taken from `/downloads/<name>`
as in the example of the developer page (an assumption, checked only against that example; --url overrides).
The state (ETags, Last-Modified, SHA-256, time) is kept next to the output in `<out>.fetch.json` unless --state says
otherwise.

Standard library only. Exit code: 0 = done (also "not modified"), 1 = error in the download, 2 = usage.
"""
import argparse
import datetime as dt
import email.utils
import hashlib
import json
import os
import sys
import tempfile
import urllib.error
import urllib.request
from pathlib import Path

VERSION = "0.1.0"
USER_AGENT = f"ModernCwDecoder-scp-update/{VERSION}"
# the database is rebuilt twice a week; the page asks for at most one poll per day
MIN_INTERVAL_S = 24 * 3600
# cap against a runaway download (the same as cw_core::limits::MAX_TEXT_FILE_BYTES)
MAX_DOWNLOAD_BYTES = 512 * 1024 * 1024
TIMEOUT_S = 60
SCP_BASE = "https://supercheckpartial.com"
FILES_PATH = "/api/v1/files"
DOWNLOAD_PATH = "/downloads/"
MAX_LIST_BYTES = 1024 * 1024

class UpdateError(Exception):
    """An error in the download, reported to the user without a traceback."""


def write_atomic(path, data):
    """Writes bytes to `path` through a temporary file in the same directory, so a failed run leaves the old file."""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=path.parent, prefix=path.name + ".", suffix=".tmp")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
        os.replace(tmp, path)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def load_state(path):
    """The saved fetch state (dict), or an empty dict when there is none or it is unreadable."""
    try:
        s = json.loads(Path(path).read_text(encoding="utf-8"))
        return s if isinstance(s, dict) else {}
    except (OSError, ValueError):
        return {}


def fetch(url, out, state_path, force=False, now=None, opener=urllib.request.urlopen):
    """Conditional download of `url` to `out`. Returns "downloaded", "not-modified" or "skipped" (polled < 24 h ago).

    The state file keeps url, etag, last_modified, sha256, bytes and checked_at (UTC, ISO 8601). A changed URL
    drops the saved ETag and Last-Modified. `now` and `opener` are for tests.
    """
    if not url.lower().startswith(("https://", "http://")):
        raise UpdateError(f"{url}: only http(s) URLs")
    now = now or dt.datetime.now(dt.timezone.utc)
    out = Path(out)
    state = load_state(state_path)
    same = state.get("url") == url and out.is_file()
    if same and not force and "checked_at" in state:
        try:
            last = dt.datetime.fromisoformat(state["checked_at"])
            if (now - last).total_seconds() < MIN_INTERVAL_S:
                return "skipped"
        except ValueError:
            pass
    headers = {"User-Agent": USER_AGENT}
    if same and state.get("etag"):
        headers["If-None-Match"] = state["etag"]
    if same and state.get("last_modified"):
        headers["If-Modified-Since"] = state["last_modified"]
    req = urllib.request.Request(url, headers=headers)
    try:
        with opener(req, timeout=TIMEOUT_S) as resp:
            data = resp.read(MAX_DOWNLOAD_BYTES + 1)
            if len(data) > MAX_DOWNLOAD_BYTES:
                raise UpdateError(f"{url}: larger than {MAX_DOWNLOAD_BYTES} bytes")
            etag, last_mod = resp.headers.get("ETag"), resp.headers.get("Last-Modified")
    except urllib.error.HTTPError as e:
        if e.code == 304 and same:
            state["checked_at"] = now.isoformat()
            write_atomic(state_path, (json.dumps(state, indent=2) + "\n").encode())
            return "not-modified"
        raise UpdateError(f"{url}: HTTP {e.code}") from e
    except (urllib.error.URLError, OSError) as e:
        raise UpdateError(f"{url}: {e}") from e
    write_atomic(out, data)
    state = {"url": url, "etag": etag, "last_modified": last_mod, "sha256": hashlib.sha256(data).hexdigest(),
             "bytes": len(data), "checked_at": now.isoformat(),
             "downloaded_at": email.utils.format_datetime(now, usegmt=True)}
    write_atomic(state_path, (json.dumps(state, indent=2) + "\n").encode())
    return "downloaded"


def list_files(base, opener=urllib.request.urlopen):
    """The SCP file list of `base` as {name: {"size": int, "etag": str, "modified": str}}."""
    req = urllib.request.Request(base + FILES_PATH, headers={"User-Agent": USER_AGENT, "Accept": "application/json"})
    try:
        with opener(req, timeout=TIMEOUT_S) as resp:
            raw = resp.read(MAX_LIST_BYTES + 1)
    except urllib.error.HTTPError as e:
        raise UpdateError(f"{req.full_url}: HTTP {e.code}") from e
    except (urllib.error.URLError, OSError) as e:
        raise UpdateError(f"{req.full_url}: {e}") from e
    if len(raw) > MAX_LIST_BYTES:
        raise UpdateError(f"{req.full_url}: file list larger than {MAX_LIST_BYTES} bytes")
    try:
        items = json.loads(raw.decode("utf-8"))
        return {str(i["name"]): {"size": int(i["size"]), "etag": str(i.get("etag", "")),
                                 "modified": str(i.get("modified", ""))} for i in items}
    except (ValueError, TypeError, KeyError, AttributeError) as e:
        raise UpdateError(f"{req.full_url}: unexpected file list ({e})") from e


def fetch_named(name, out, state_path, force=False, now=None, base=SCP_BASE, url=None,
                opener=urllib.request.urlopen):
    """Downloads the SCP file `name` found in the file list. Returns "downloaded", "not-modified" or "skipped".

    Order: within 24 h of the last check nothing is requested; otherwise the list is read, and when the listed ETag
    equals the saved one (and `out` exists) nothing is downloaded. A downloaded file whose size differs from the list
    is an error and the old copy stays. The state also keeps list_etag, modified and sha256_matches_list_etag.
    """
    now = now or dt.datetime.now(dt.timezone.utc)
    out = Path(out)
    url = url or base + DOWNLOAD_PATH + name
    state = load_state(state_path)
    same = state.get("name") == name and out.is_file()
    if same and not force and "checked_at" in state:
        try:
            if (now - dt.datetime.fromisoformat(state["checked_at"])).total_seconds() < MIN_INTERVAL_S:
                return "skipped"
        except ValueError:
            pass
    files = list_files(base, opener)
    if name not in files:
        raise UpdateError(f"{name}: not in the file list (have: {', '.join(sorted(files))})")
    entry = files[name]
    if entry["size"] > MAX_DOWNLOAD_BYTES:
        raise UpdateError(f"{name}: listed size {entry['size']} above {MAX_DOWNLOAD_BYTES} bytes")
    if same and entry["etag"] and state.get("list_etag") == entry["etag"]:
        state["checked_at"] = now.isoformat()
        write_atomic(state_path, (json.dumps(state, indent=2) + "\n").encode())
        return "not-modified"
    old = out.read_bytes() if out.is_file() else None
    r = fetch(url, out, state_path, force=True, now=now, opener=opener)
    st = load_state(state_path)
    if r == "downloaded" and st.get("bytes") != entry["size"]:
        if old is None:
            out.unlink(missing_ok=True)
        else:
            write_atomic(out, old)
        Path(state_path).unlink(missing_ok=True)
        raise UpdateError(f"{name}: got {st.get('bytes')} bytes, the list says {entry['size']}; old copy kept")
    st.update({"name": name, "list_etag": entry["etag"], "modified": entry["modified"],
               "sha256_matches_list_etag": st.get("sha256") == entry["etag"].strip('"').lower()})
    write_atomic(state_path, (json.dumps(st, indent=2) + "\n").encode())
    return r


def main(argv=None):
    """Command line entry point; returns the exit code."""
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = p.add_subparsers(dest="cmd", required=True)
    f = sub.add_parser("fetch", help="conditional download of one SCP file")
    src = f.add_mutually_exclusive_group(required=True)
    src.add_argument("--name", help="file name from the SCP file list, e.g. MASTER.SCP or MASTERDX.SCP")
    src.add_argument("--url", help="file URL (no file list, no size check)")
    f.add_argument("--out", required=True, type=Path)
    f.add_argument("--state", type=Path, help="state file (default: <out>.fetch.json)")
    f.add_argument("--force", action="store_true", help="ignore the 24 h interval (the ETag is still sent)")
    a = p.parse_args(argv)
    try:
        state = a.state or a.out.with_name(a.out.name + ".fetch.json")
        if a.name:
            r = fetch_named(a.name, a.out, state, force=a.force)
        else:
            r = fetch(a.url, a.out, state, force=a.force)
        print({"downloaded": f"downloaded {a.out}", "not-modified": "not modified, cached copy kept",
               "skipped": "checked less than 24 h ago, nothing requested (use --force)"}[r])
    except UpdateError as e:
        print(f"error: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
