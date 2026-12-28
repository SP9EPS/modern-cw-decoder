// A folder for the files of a test, under the temporary folder of the system. It goes away when the process ends, also after a test that failed or an
// error nobody caught (not when the process is killed).
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

/** Makes an empty folder whose name begins with `prefix` and gives its path. */
export function tempDir(prefix) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  process.on('exit', () => fs.rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 }));
  return dir;
}
