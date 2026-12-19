# Contributing

Thank you for helping. Ideas, bug reports, translations and pull requests are welcome.
Polish version: [CONTRIBUTING.pl.md](CONTRIBUTING.pl.md).

## Bug reports

Bad decoding is the most useful report. Open an issue and include a short recording
(10 to 60 seconds), what was really sent if you know it, the version and your settings.
The full list is in the [README](README.md#report-a-problem).

## Pull requests

- Before a larger change, open an issue so we can talk about it.
- Run the checks for what you changed: [Building, Checks](guide/building.md#checks).
- Keep the decoding untouched unless the change is about decoding: the quality gates
  (`cw-cli gate`) must give the same numbers, and new gate files are a separate change.
- Every UI change goes to both editions: the desktop program (`cw-app`) and the web
  version (`web/`). Labels, layout and behaviour should be the same.
- Code and comments in English. No new dependencies without a discussion. No `unsafe`,
  and no `unwrap()` / `expect()` in libraries.
- Do not add recordings of other stations to the repository (only short scripts,
  hashes and results).

## Translations

The interface is available in 16 languages. English and Polish are the source;
the other languages were translated without review by native speakers, so corrections
are very welcome. The texts are in `tools/i18n/langs/<code>.txt`. After a change run
`python3 tools/i18n/gen.py`, then the i18n tests in `tools/i18n` and
`node tools/web/test-i18n.mjs`. A pull request with a single corrected language is fine.

## License

By contributing you agree that your work is licensed under the Apache License 2.0
(see [LICENSE](LICENSE)).
