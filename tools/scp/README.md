# tools/scp

`update.py` refreshes the callsign book `MASTER.SCP` from the Super Check Partial site (https://supercheckpartial.com).
Standard library only (`urllib`). It is run by hand or by `SCP_SOURCE=site bash tools/web/build.sh`; the decoder itself
has no network access.

```
python3 tools/scp/update.py fetch --name MASTER.SCP --out data/scp/MASTER.SCP
python3 tools/scp/update.py fetch --url <URL> --out FILE      # no file list, no size check
```

`fetch` follows the SCP developer page: User-Agent `ModernCwDecoder-scp-update/<version>`, `If-None-Match` /
`If-Modified-Since` from the saved state (`<out>.fetch.json`), 304 keeps the cached copy, no request within 24 h of the
last check unless `--force`. With `--name` it first reads the file list (`/api/v1/files`, `[{name, size, etag, modified}]`):
an unchanged list ETag means no download, and a download whose size differs from the list is rejected (old copy kept).
The list has no URL field; the file is taken from `/downloads/<name>` after the example on the developer page (not yet
confirmed on the real site; `--url` overrides). Files in the list on 2026-11-29: `MASTER.SCP`, `MASTERDX.SCP` (no US/VE),
`MASTERSS.SCP`, `MASUSVE.SCP`, the same in `.DTA` and `.LIS` formats, `SCP.DB` (SQLite), `stats.json`.

Replacing `databases/MASTER.SCP` changes context decoding and the `mycall`/`callrep` measurements: commit it on its own.

`active.py` makes `databases/active-calls.txt`, the callsigns of ordinary traffic with their weights, from the daily zip files of the
archive of the Reverse Beacon Network (it downloads nothing; the rules are at the top of the script, the format in `docs/scp.md`):

```
python3 tools/scp/active.py FOLDER_OF_ZIPS databases/MASTER.SCP databases/active-calls.txt --first 20251214 --last 20261125
```

It changes decoding as well: commit the new file on its own.

Tests: `pytest` in this directory (a local HTTP server and a small invented archive, no network).
