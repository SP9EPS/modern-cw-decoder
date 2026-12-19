"""Tests of tools/scp/update.py on a local HTTP server (no network)."""
import datetime as dt
import http.server
import json
import threading

import pytest

import update

class Handler(http.server.BaseHTTPRequestHandler):
    body = b"SCPDATA"
    etag = '"v1"'
    seen = []

    def do_GET(self):
        Handler.seen.append(dict(self.headers))
        if self.headers.get("If-None-Match") == Handler.etag:
            self.send_response(304)
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("ETag", Handler.etag)
        self.send_header("Content-Length", str(len(Handler.body)))
        self.end_headers()
        self.wfile.write(Handler.body)

    def log_message(self, *args):
        pass


@pytest.fixture
def server():
    Handler.seen, Handler.body, Handler.etag = [], b"SCPDATA", '"v1"'
    srv = http.server.HTTPServer(("127.0.0.1", 0), Handler)
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    yield f"http://127.0.0.1:{srv.server_port}/downloads/scp.db"
    srv.shutdown()


def test_fetch_downloads_then_uses_etag_and_interval(tmp_path, server):
    out, state = tmp_path / "SCP.DB", tmp_path / "state.json"
    t0 = dt.datetime(2026, 11, 29, 12, 0, tzinfo=dt.timezone.utc)
    assert update.fetch(server, out, state, now=t0) == "downloaded"
    assert out.read_bytes() == b"SCPDATA"
    assert Handler.seen[0]["User-Agent"].startswith("ModernCwDecoder-scp-update/")
    assert "If-None-Match" not in Handler.seen[0]
    assert json.loads(state.read_text())["etag"] == '"v1"'
    # within 24 h: no request at all
    assert update.fetch(server, out, state, now=t0 + dt.timedelta(hours=5)) == "skipped"
    assert len(Handler.seen) == 1
    # after 24 h: conditional request, 304, cached copy kept
    assert update.fetch(server, out, state, now=t0 + dt.timedelta(hours=25)) == "not-modified"
    assert Handler.seen[1]["If-None-Match"] == '"v1"'
    assert out.read_bytes() == b"SCPDATA"
    # a new file on the server replaces the copy
    Handler.body, Handler.etag = b"SCPDATA2", '"v2"'
    assert update.fetch(server, out, state, now=t0 + dt.timedelta(hours=50)) == "downloaded"
    assert out.read_bytes() == b"SCPDATA2"


def test_fetch_force_still_sends_etag(tmp_path, server):
    out, state = tmp_path / "SCP.DB", tmp_path / "state.json"
    t0 = dt.datetime(2026, 11, 29, 12, 0, tzinfo=dt.timezone.utc)
    update.fetch(server, out, state, now=t0)
    assert update.fetch(server, out, state, force=True, now=t0) == "not-modified"
    assert Handler.seen[1]["If-None-Match"] == '"v1"'


def test_fetch_http_error_keeps_old_file(tmp_path, server):
    out, state = tmp_path / "SCP.DB", tmp_path / "state.json"
    out.write_bytes(b"OLD")
    with pytest.raises(update.UpdateError, match="HTTP 404"):
        update.fetch(server.replace("/downloads/scp.db", "/missing"), out, state,
                     opener=lambda req, timeout: (_ for _ in ()).throw(
                         update.urllib.error.HTTPError(req.full_url, 404, "nf", {}, None)))
    assert out.read_bytes() == b"OLD"


def test_fetch_rejects_non_http_urls(tmp_path):
    with pytest.raises(update.UpdateError):
        update.fetch("file:///etc/passwd", tmp_path / "x", tmp_path / "s.json")


class ListHandler(http.server.BaseHTTPRequestHandler):
    """Serves /api/v1/files (the shape of the real answer, 2026-11-29) and /downloads/<name>."""
    files = {}
    listed_size = None
    seen = []

    def do_GET(self):
        ListHandler.seen.append(self.path)
        if self.path == "/api/v1/files":
            body = json.dumps([{"name": n, "size": ListHandler.listed_size or len(b),
                                "etag": update.hashlib.sha256(b).hexdigest(),
                                "modified": "2026-11-27T00:04:08.697522129Z"}
                               for n, b in ListHandler.files.items()]).encode()
        elif self.path.startswith("/downloads/") and self.path[11:] in ListHandler.files:
            body = ListHandler.files[self.path[11:]]
        else:
            self.send_response(404)
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


@pytest.fixture
def scp_site():
    ListHandler.files, ListHandler.listed_size, ListHandler.seen = {"SCP.DB": b"DB-v1", "MASTER.SCP": b"W1AW\n"}, None, []
    srv = http.server.HTTPServer(("127.0.0.1", 0), ListHandler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{srv.server_port}"
    srv.shutdown()


T0 = dt.datetime(2026, 11, 29, 12, 0, tzinfo=dt.timezone.utc)


def test_fetch_named_uses_the_file_list_etag(tmp_path, scp_site):
    out, state = tmp_path / "SCP.DB", tmp_path / "s.json"
    assert update.fetch_named("SCP.DB", out, state, now=T0, base=scp_site) == "downloaded"
    assert out.read_bytes() == b"DB-v1"
    s = json.loads(state.read_text())
    assert s["sha256_matches_list_etag"] is True and s["modified"].startswith("2026-11-27")
    assert ListHandler.seen == ["/api/v1/files", "/downloads/SCP.DB"]
    # within 24 h: no request; after: only the list, the file is unchanged
    assert update.fetch_named("SCP.DB", out, state, now=T0 + dt.timedelta(hours=1), base=scp_site) == "skipped"
    assert update.fetch_named("SCP.DB", out, state, now=T0 + dt.timedelta(hours=25), base=scp_site) == "not-modified"
    assert ListHandler.seen[2:] == ["/api/v1/files"]
    # a rebuilt file: a new list ETag, downloaded again
    ListHandler.files["SCP.DB"] = b"DB-v2"
    assert update.fetch_named("SCP.DB", out, state, now=T0 + dt.timedelta(hours=50), base=scp_site) == "downloaded"
    assert out.read_bytes() == b"DB-v2"


def test_fetch_named_size_mismatch_keeps_the_old_copy(tmp_path, scp_site):
    out, state = tmp_path / "SCP.DB", tmp_path / "s.json"
    out.write_bytes(b"OLD")
    ListHandler.listed_size = 999
    with pytest.raises(update.UpdateError, match="old copy kept"):
        update.fetch_named("SCP.DB", out, state, now=T0, base=scp_site)
    assert out.read_bytes() == b"OLD"


def test_fetch_named_unknown_name_lists_what_exists(tmp_path, scp_site):
    with pytest.raises(update.UpdateError, match="MASTER.SCP"):
        update.fetch_named("NOPE.DB", tmp_path / "x", tmp_path / "s.json", now=T0, base=scp_site)


def test_list_files_rejects_unexpected_json(tmp_path):
    class Resp:
        def __init__(self, body):
            self.body = body

        def __enter__(self):
            return self

        def __exit__(self, *a):
            return False

        def read(self, n):
            return self.body

    with pytest.raises(update.UpdateError, match="unexpected"):
        update.list_files("http://x", opener=lambda req, timeout: Resp(b'{"name": 1}'))
    got = update.list_files("http://x", opener=lambda req, timeout: Resp(
        b'[{"name":"SCP.DB","size":2842624,"etag":"994a","modified":"2026-11-27T00:04:08Z"}]'))
    assert got["SCP.DB"]["size"] == 2842624
