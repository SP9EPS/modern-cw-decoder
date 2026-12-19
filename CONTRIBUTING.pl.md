# Współpraca

Dziękujemy za pomoc. Pomysły, zgłoszenia błędów, tłumaczenia i pull requesty są mile
widziane. Wersja angielska: [CONTRIBUTING.md](CONTRIBUTING.md).

## Zgłoszenia błędów

Najbardziej pomaga zgłoszenie złego dekodowania. Otwórz zgłoszenie (issue) i dołącz
krótkie nagranie (10–60 sekund), co naprawdę nadano (jeśli wiesz), wersję i ustawienia.
Pełna lista jest w [README](README.pl.md).

## Pull requesty

- Przed większą zmianą otwórz zgłoszenie, żebyśmy mogli to omówić.
- Uruchom kontrole dla tego, co zmieniłeś: [Budowanie, Kontrole](guide/building.md#checks).
- Nie zmieniaj dekodowania, jeśli zmiana go nie dotyczy: bramki jakości (`cw-cli gate`)
  muszą dawać te same liczby, a nowe pliki bramek to osobna zmiana.
- Każda zmiana interfejsu trafia do obu wydań: programu (`cw-app`) i strony (`web/`).
  Napisy, układ i zachowanie mają być takie same.
- Kod i komentarze po angielsku. Bez nowych zależności bez rozmowy. Bez `unsafe` i bez
  `unwrap()` / `expect()` w bibliotekach.
- Nie dodawaj do repozytorium nagrań cudzych stacji (tylko skrypty, skróty i wyniki).

## Tłumaczenia

Interfejs jest w 16 językach. Źródłem są angielski i polski; pozostałe języki tłumaczono
bez korekty native speakerów, więc poprawki są bardzo mile widziane. Teksty są w
`tools/i18n/langs/<kod>.txt`. Po zmianie uruchom `python3 tools/i18n/gen.py`, testy
w `tools/i18n` i `node tools/web/test-i18n.mjs`. Pull request z poprawką jednego języka
jest w porządku.

## Licencja

Wkładając swoją pracę zgadzasz się, że obowiązuje ją licencja Apache 2.0 (zob.
[LICENSE](LICENSE)).
