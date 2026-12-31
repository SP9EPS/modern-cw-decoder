<div align="center">

[English](README.md) · **Polski**

# Modern CW Decoder

**Dekoder alfabetu Morse'a (CW) oparty na uczeniu maszynowym (Machine Learning), dla krótkofalowców: w przeglądarce, bez instalowania czegokolwiek, oraz jako program na Windows, który współpracuje też z Twoim radiem, odbiornikiem SDR i N1MM Logger+.**

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Download for Windows](https://img.shields.io/badge/download-Windows%20x64-0078D6.svg)](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)
[![Try it in the browser](https://img.shields.io/badge/try%20it-in%20the%20browser-2ea44f.svg)](https://sp9eps.github.io/modern-cw-decoder/)
[![Made with Rust](https://img.shields.io/badge/made%20with-Rust-orange.svg)](https://www.rust-lang.org)
[![WebAssembly](https://img.shields.io/badge/runs%20on-WebAssembly-654FF0.svg)](https://sp9eps.github.io/modern-cw-decoder/)

**[Otwórz w przeglądarce](https://sp9eps.github.io/modern-cw-decoder/)** &nbsp;·&nbsp; **[Pobierz dla Windows](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)**

<img src="assets/screenshots/app-contest-light.png" alt="Modern CW Decoder w obszarze Contest, jasny motyw: odczytane litery na waterfallu, tekst stacji z pasma, następne stacje do zawołania i karta wymiany" width="860">

</div>

**[Co potrafi](#co-potrafi)** · **[Szybki start](#szybki-start)** · **[Co nowego](#co-nowego)** ·
**[Jak dobrze działa](#jak-dobrze-działa)** ·
**[Podręcznik funkcji ze zrzutami ekranu](guide/features.pl.md)**: każda funkcja krok po kroku.

---

## Po co jeszcze jeden dekoder CW?

Doświadczeni operatorzy nie czytają CW, odmierzając kropki; rozpoznają rytm i kontekst.
Klasyczne dekodery tego nie potrafią. Potrafi to model **Machine Learning** (uczenia
maszynowego): uczy się z milionów przykładów, jak brzmi CW, podobnie jak Ty uczyłeś się go
ze słuchu. I tak samo jak Ty nie poprzestaje na pierwszej próbie. Gdy program nie jest
pewien nadania, przechodzi je jeszcze raz, od początku do końca.

Działa na zwykłym komputerze, natywnie w Windows i w karcie przeglądarki. Powstał z myślą
o rozmowach, zawodach i pile-upach DX.

**Tryb Nauka uczy na żywym paśmie, nie na symulacji.** Typowe aplikacje do nauki odtwarzają
wygenerowany tekst. Tutaj ćwiczysz na prawdziwych stacjach, które nadają właśnie teraz, z
prawdziwym szumem, zanikami i prawdziwymi „rękami”, a dekoder jest Twoim kluczem odpowiedzi:
najpierw czytasz ze słuchu, a tekst pojawia się dopiero po ustawionym przez Ciebie opóźnieniu.
Zobacz [Nauka](#nauka-ćwicz-czytanie-cw-na-żywym-paśmie).

## Co nowego

Większość tytułów prowadzi do opisu w podręczniku.

**Nowe w wersji 0.0.8**

- **[Znaki w zwykłych łącznościach](guide/how-it-reads.md#on-ordinary-traffic).** Lista znaków pochodzi teraz z całego roku raportów
  odbioru: ma 41 018 znaków, których nie znają programy zawodnicze (było 11 230), w tym 6105 z ukośnikiem (`EA8/SP9XYZ`, `SP9XYZ/P`).
  Znak, który wypada na granicy dwóch części tekstu, czeka, aż będzie słychać go w całości. Program pamięta też dobrze odczytany
  znak, którego nie ma na żadnej liście. Na siedmiu kolejnych dniach prawdziwego ruchu, na których tego nie dostrajaliśmy, znak stacji
  był dobry w **84,3%** miejsc zamiast 80,8%.
- **[Cofanie w czasie na waterfallu](guide/features.pl.md#przybliżanie-waterfalla).** Znak uciekł? Zatrzymaj obraz przyciskiem pauzy
  albo klawiszem T i przeciągnij go wstecz, do ok. czterech minut. Dekoder w tym czasie pracuje dalej, a jedno kliknięcie wraca do
  „teraz”.
- **[Dużo więcej sygnałów naraz](guide/sdr.md#three-ways-to-use-it)** (program, odbiornik SDR w trybie **Pasmo**). Zamiast 32 dekoderów
  program sam używa teraz 32, 128 albo 256, zależnie od procesora, a ręcznie można wybrać do dwóch razy tyle (najwyżej 512).
  Na nagraniu z pół godziny zatłoczonego pasma w zawodach CW 256 dekoderów odczytało 1,5 raza tyle różnych znaków co 32. Tak pełne pasmo
  wymaga szybkiego procesora; gdy komputer nie nadąża, program zmniejsza tę liczbę i mówi o tym.
- **CW albo RTTY w trybie Pasmo.** Wybierasz, co jest dekodowane. Przełącznika „Dekoduj też RTTY”, który czytał jedno i drugie naraz,
  już nie ma.
- **Spoty czekają na loggera.** Wszystko ponad 60 spotów na minutę było dotąd wyrzucane; teraz czekają na swoją kolej, do 300 na minutę.

**Nowe w wersji 0.0.7**

- **[Przybliżanie waterfalla](guide/features.pl.md#przybliżanie-waterfalla).** Przytrzymaj Ctrl i pokręć kółkiem nad dwiema stacjami
  blisko siebie, a na telefonie rozsuń dwa palce: każda dostanie własny ślad, aż do widoku szerokiego na 100 Hz. Przeciągnij
  obraz, żeby przesunąć się po paśmie. W programie tak samo przybliża się obraz całego pasma z odbiornika SDR.
- **[Znaki w zwykłych łącznościach](guide/how-it-reads.md#on-ordinary-traffic).** Poza zawodami ok. połowy stacji nie ma na liście
  znaków, której używają programy zawodnicze. Dekoder zna teraz o 11 230 znaków więcej i wie, jak często każdy z nich nadaje.
  Pamięta też znaki podane w rozmowie: zła kopia staje się znakiem podanym wcześniej, a `SP 9XYZ`, rozcięte przez wolną rękę, jest
  znowu jednym słowem. Na siedmiu dniach prawdziwego ruchu, na których tego nie dostrajaliśmy, znak stacji był dobry w
  **79,5%** miejsc zamiast 67,4%.
- **Bez znaków z uciętym początkiem.** Gdy naciśniesz Start albo przejdziesz z „Jeden” na „Wiele” w środku znaku, usłyszany kawałek
  (`P9XYZ` z `SP9XYZ`) zostaje w tekście, ale nie trafia już na listę, na karty ani do spotów.
- **[Dwie stacje tuż obok siebie](guide/how-it-reads.md#on-simulated-signals).** Druga opinia usuwa obcą stację z dźwięku, zanim zacznie
  czytać. Przy odstępie 8–35 Hz zostaje jedna czwarta złych znaków, a przy 35–150 Hz trochę więcej niż jedna trzecia (symulacja).
  W „Wiele” każdy kanał zostaje teraz przy swojej stacji: o 36% mniej złych znaków, gdy druga nadaje 15–60 Hz obok.
- **Start, Stop i pliki nie zatrzymują już okna** (Windows). Dekoder powstaje w tle, a odbiornik też otwiera się w tle.
- **Odbiornik, który znika i wraca.** Po przerwie w kablu odbiór rusza dalej sam, teraz także na stronie, a godziny obok
  tekstu zostają prawdziwe. Znak przecięty taką przerwą nie liczy się już jako znak, a stacja,
  która woła zaraz po powrocie, jest czytana od pierwszej litery.
- **[Nowe nazwy i nowy porządek w paczkach dla Windows](#program-na-windows).** Każdą wersję rozpakuj do osobnego folderu.

**Nowe w wersji 0.0.6**

- **[Czystsze karty i notatki](guide/features.pl.md#obszary-pracy-ragchew-contest-i-dx).** Karta wymiany o połowę rzadziej pokazuje
  znak, którego nie ma: na nagraniach zawodów CW z 620 nieznanych nazw stacji wołanej zostało **297**. Jeden zły odczyt
  nie zastępuje już znaku stacji, która woła CQ, a notatki QSO nie mieszają danych obu stron łączności.
- **[Szybsze poprawki w trybie Wiele](guide/features.pl.md#druga-opinia).** Druga opinia czyta teraz już w trakcie nadawania. Na
  symulowanym paśmie znak stacji jest poprawiony po ok. **3 sekundach** zamiast 5,5–5,8.
- **[Rozmowy w siedmiu dalszych językach](guide/how-it-reads.md#conversations-in-seven-more-languages).** Gdy stacja nadaje po
  polsku, niemiecku, czesku, fińsku, hiszpańsku, włosku albo francusku, druga opinia to rozpoznaje i czyta z modelem tych
  języków. W symulowanych rozmowach zniknęło od 27 do 52% błędnych znaków. Imiona, miejscowości i znaki stacji nic
  na tym nie zyskują.
- **[Druga stacja tuż obok](guide/how-it-reads.md#on-simulated-signals).** Gdy bliżej niż 50 Hz od Twojej stacji nadaje naraz druga,
  druga opinia nie pogarsza już tekstu: 38,7 złych znaków na 100 zamiast 43,9 (symulacja).
- **[Tekst zawodów w liniach](guide/features.pl.md#transkrypt).** W tekście jednej częstotliwości każde CQ, każde TU i każda zmiana stacji zaczyna nową
  linię, a słowa rutynowe, takie jak `CQ` i `TU`, mają własny kolor. Numer wołającego odczytany tylko raz jest pomarańczowy:
  sprawdź go ze słuchu.
- **[Czekaj dłużej, popraw dokładniej](guide/features.pl.md#druga-opinia).** Nowy przełącznik do rozmów z jedną stacją, domyślnie
  wyłączony: trochę mniej błędów, a każda poprawka o ok. sekundę później.
- **[Strona działa w całości bez internetu](#wypróbuj-w-przeglądarce)** po pierwszej wizycie, z kontekstem i drugą
  opinią. Na wolnym komputerze pomija część poprawek, a dźwięk nie ginie.
- **[Paczka dla Windows z bibliotekami SDR w środku](#program-na-windows)** i mała, z samym mostem, który daje
  stronie dźwięk z odbiornika SDR.

Skrypt przez wiele godzin klikał też, pisał i otwierał pliki na chybił trafił w obu wydaniach. Ani razu nie doszło do awarii, ale
wyszło 28 usterek i wszystkie są naprawione.

Dodane wcześniej w grudniu 2026:

**Czyta więcej, a zmyśla mniej**

- **[Druga opinia](guide/features.pl.md#druga-opinia).** Gdy program nie jest pewien tekstu,
  drugi dekoder, zbudowany zupełnie inaczej, czyta go jeszcze raz z dźwięku i poprawia po kilku
  sekundach, jeszcze w trakcie nadawania. Na prawdziwych nagraniach z zawodów znak stacji wołającej był dzięki niej
  w tekście w **64,9%** łączności z logów, a bez niej w 58,7%. W nadaniach, które przeczytała
  drugi raz, było o jedną trzecią mniej znaków, których nie ma żadna znana stacja. Poprawione
  litery i cyfry są podkreślone, a pierwszy odczyt zobaczysz po najechaniu myszą. Druga opinia
  czyta też za filtrem CW odbiornika, do około 150 Hz. Jest domyślnie włączona; wyłączysz ją
  w Ustawieniach, karta **Kontekst**.
- **[Rozmowy, klucz sztorcowy i bug](guide/features.pl.md#druga-opinia).** Rozmowa poprawia się
  już w trakcie nadawania. Teraz pomaga w tym także druga opinia: wie, jak rozmawiają
  krótkofalowcy, i czyta też to, co nadano ręcznie, gdzie litery są często dobre, a odstępy
  błędne. W symulowanych rozmowach udział błędnych liter spadł z 8,44% do **2,43%** przy nadawaniu
  ręcznym i z 2,24% do **0,29%** przy kluczu elektronicznym.
- **[RTTY w zanikach](guide/features.pl.md#zawody-rtty).** Odczyt śledzi poziom każdego z dwóch
  tonów, więc zaniki selektywne mniej mu szkodzą. Poprawianie tekstu po końcu nadania jest do
  wypróbowania; domyślnie jest wyłączone.

**Pracuje z Tobą na paśmie**

- **[Następne stacje](guide/features.pl.md#następne-stacje).** Karta w obszarze Contest podaje do
  trzech stacji, które możesz zawołać, i mówi, co każda z nich robi: woła CQ, powtarza CQ, jest w
  trakcie łączności. W programie na Windows `Ctrl+Enter` przestraja radio na tę stację, jedna linia
  mówi, czyj znak tam słychać, a `Ctrl+R` wraca na poprzednie miejsce. Radio rusza się tylko na Twoje
  polecenie.
- **[SDR w tle](guide/features.pl.md#sdr-w-tle)** (Windows). Pracujesz na swoim radiu jak zawsze, a
  odbiornik SDR obok słucha za Ciebie całego pasma. Jego stacje trafiają na tę samą kartę.
- **[Gdzie DX naprawdę słucha](guide/features.pl.md#gdzie-dx-naprawdę-słucha).** W pile-upie program
  potrafi czytać także wołających, do 32 naraz. Znajduje tego, któremu DX właśnie odpowiedział, i
  pokazuje, gdzie on wołał, na przykład `+0,9 kHz`, oraz w którą stronę DX się przesuwa. Domyślnie
  wyłączone.
- **[Miejsce na CQ](guide/features.pl.md#miejsce-na-cq)** (`Q`). Do trzech cichych miejsc na paśmie,
  każde z odległością do najbliższego sygnału. Potrzebne są do tego SDR i program na Windows; bez
  nich zobaczysz tylko, czy jest cicho tam, gdzie stoi radio. „Cicho” nie znaczy „wolne”: posłuchaj
  i zapytaj `QRL?`.
- **[Powtórka z DX-a](guide/features.pl.md#powtórka-z-dx-a)** (`V`). DX Ci odpowiedział? Krótki film z
  tej łączności jest gotowy, z dźwiękiem, waterfallem i literami: do obejrzenia, zapisania i pokazania
  znajomym. Sam program nigdzie go nie wysyła.

**Na ekranie i obok loggera**

- **[Litery na waterfallu](guide/features.pl.md#litery-na-waterfallu).** Odczytane litery leżą na
  sygnale, z którego pochodzą. W widoku pionowym obok sygnału stoją całe słowa.
- **[N1MM Logger+ mówi dekoderowi, co wie](guide/features.pl.md#dane-z-n1mm-logger)** (Windows,
  domyślnie wyłączone). Program bierze z loggera częstotliwość, Twój znak, zawody i stacje już zrobione
  (`B4`), a kartę wymiany zamyka, gdy łączność jest zapisana.
- **[Sprawdzenie logu po zawodach](guide/features.pl.md#sprawdzenie-logu-po-zawodach).** Jedno polecenie
  porównuje znaki w Twoim logu N1MM z tymi, które program odczytał, i wypisuje wpisy, którym warto
  przyjrzeć się drugi raz.
- **[Strona działa dalej, gdy zasłania ją logger](guide/sdr.md#the-web-page).** Z odbiornikiem SDR na stronie
  dźwięk już nie ginie, gdy jej karta jest zasłonięta.
- **[83 zawody](guide/features.pl.md#regulamin-zawodów)** w katalogu zamiast 9: 69 na CW i 14 na RTTY.
  Cztery z nich zabraniają używania dekoderów i program o tym mówi.
- **Więcej sygnałów naraz.** Tryb **Wiele** czyta domyślnie do 16 sygnałów, a jeśli pozwolisz, do 32
  (było 8 i 16).
- **Mniej niespodzianek o trzeciej w nocy.** Lista znaków stoi w miejscu, gdy masz na niej kursor. Alarm
  działa także w zminimalizowanym oknie. Program mówi wprost, gdy nie ma wyjścia dźwięku albo gdy dekoder
  przestał działać.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-second-opinion-light.png" alt="Druga opinia w obszarze Contest: zmienione litery podkreślone w tekście i poprawiony numer na karcie wymiany z przekreślonym pierwszym odczytem"></td>
    <td width="50%"><img src="assets/screenshots/app-next-stations-light.png" alt="Karta Następne stacje: trzy stacje z tym, co każda z nich robi, i przyciski Dalej, Przypnij, Pomiń, Słuchaj i Cofnij"></td>
  </tr>
  <tr>
    <td align="center"><b>Druga opinia</b>: to, co zmieniła, jest podkreślone</td>
    <td align="center"><b>Następne stacje</b>: kogo zawołać i co właśnie robi</td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-callers-light.png" alt="Obszar DX z włączonym Czytaj wołających: zmierzone miejsce nasłuchu na karcie DX i trójkąty na waterfallu tam, gdzie DX odpowiadał"></td>
    <td width="50%"><img src="assets/screenshots/app-cq-place-light.png" alt="Miejsce na CQ: trzy ciche miejsca zaznaczone na obrazie pasma i wypisane z najbliższym sygnałem"></td>
  </tr>
  <tr>
    <td align="center"><b>Czytaj wołających</b>: gdzie DX naprawdę słucha</td>
    <td align="center"><b>Miejsce na CQ</b>: trzy ciche miejsca na paśmie</td>
  </tr>
</table>

Wszystkie zrzuty ekranu pokazują sygnały symulowane, a znaki wywoławcze to tylko przykłady.

## Jak dobrze działa

### Na prawdziwych nagraniach z zawodów

Osiem półgodzinnych nagrań z pasm 160, 40, 20 i 10 m, z jednego
odbiornika szerokopasmowego. Program (sieć neuronowa v7) odczytał na nich każdy sygnał, raz bez
drugiej opinii i raz z nią. Prawidłowe odpowiedzi pochodzą z publicznych logów zawodów, a nie z
żadnego dekodera: stacja liczy się jako odczytana, gdy jej znak stoi w tekście o czasie i na
częstotliwości zapisanej łączności.

| Prawdziwe nagrania, 33 702 zapisane łączności | Bez drugiej opinii | Z drugą opinią |
|---|---:|---:|
| Odczytane **stacje wołające** | 58,7% | **64,9%** |
| Odczytane **stacje na CQ** (ok. 32 500 łączności, wcześniejsza wersja drugiej opinii) | 82,8% | **85,4%** |
| Znaki w tekście, których nie ma żadna znana stacja (na godzinę jednego sygnału, w nadaniach czytanych drugi raz) | 72,75 | **49,00** |

Pierwszy wiersz wymaga wyjaśnienia. W około trzech na cztery takie łączności program odczytał znak tylko
w odpowiedzi stacji na CQ, razem z raportem, a nie w wywołaniu samego wołającego (policzone z poprzednią
siecią). Liczą się tylko łączności, które są w obu logach i w których odbiornik słyszał stację na CQ.

Najwięcej zyskują najsłabsze sygnały: 8,3 punktu wobec 2,8 punktu dla średnich (chodzi o siłę stacji
na CQ). Ostatni wiersz tabeli przypomina o jednym: na zatłoczonym paśmie program pokazuje wszystko, co
jego zdaniem usłyszał, i część z tego jest błędna.

### Na zwykłym ruchu CW

Dwa dni robocze grudnia 2026, całe pasma z tego samego odbiornika: 172 nagrania po dziewięć i pół minuty, od 160 do 15 m.
Prawidłowe odpowiedzi pochodzą z [Reverse Beacon Network](https://www.reversebeacon.net): to stacje, których CQ usłyszały jego
odbiorniki w Europie, gdy sygnał był także u nas. Dalsze 24 nagrania, pełne zakłóceń, nie są jeszcze policzone.

| Prawdziwe nagrania, zwykły ruch | Wersja 0.0.4, bez drugiej opinii | Wersja 0.0.6, z drugą opinią |
|---|---:|---:|
| Stacje wołające CQ, odczytane choć raz (2728) | 44,2% | **53,5%** |
| To samo, liczone na pojedyncze nadania (7591) | 33,2% | **43,5%** |
| Śmieci w tekście, znaków na godzinę jednego sygnału | 477 | **402** |
| Znaki stacji, których nie zna żadna lista, na godzinę jednego sygnału | 86,9 | 87,0 |

Wersja 0.0.7 zna też znaki ze zwykłego ruchu i pamięta te, które padły w rozmowie. Na 1967 nagraniach, każde z jedną stacją, razem
59 godzin z siedmiu innych dni bez zawodów, znak tej stacji był dobry w **79,5%** miejsc, w których stoi w tekście cały albo
uszkodzony. W wersji 0.0.6 było to 67,4%.

Wersja 0.0.8 ma listę znaków z całego roku, przed przecięciem tekstu czeka na resztę słowa i pamięta znaki, których nie ma na żadnej
liście. Siedem kolejnych dni, 1872 nagrania, 57 godzin: dobre **84,3%** miejsc, a z regułami wersji 0.0.7 80,8%.

### Na sygnałach symulowanych

Jeden trudny test, taki sam dla wszystkich trzech: losowe teksty z zawodów z szumem, zanikami, trzaskami,
ręcznym nadawaniem i sąsiednimi stacjami, od sygnałów bardzo słabych do mocnych, razem 53 947 liter, cyfr i odstępów.

| Sygnały symulowane | Błędne litery |
|---|---:|
| Klasyczny dekoder, który odmierza kropki i kreski | 73,2% |
| Nasza sieć neuronowa z kontekstem | 8,95% |
| To samo z drugą opinią | **4,06%** |

Znaki stacji z tego testu są na liście znanych znaków w programie i to pomaga dwóm ostatnim wierszom.
Osobny test używa znaków spoza tej listy: tam druga opinia zmniejsza liczbę błędów z 5,99% do 1,82%.

Na samym symulowanym szumie, bez żadnego sygnału (40 fragmentów), obecna wersja nie napisała ani jednego
znaku.

Kilka rzeczy zmierzono ostatnio jeszcze z poprzednią siecią (v6): na prawdziwym nagraniu pile-upu (4 stacje,
3,5 minuty) program odczytał dokładnie 12 znaków wywoławczych; w krótkich symulowanych nadaniach z zawodów
mylił się w 2,1% liter, a w długich w 0,0% przy kluczu elektronicznym i w 1,7% przy nadawaniu ręcznym.

### Co dał każdy nowy pomysł

Nazwa pomysłu jest wytłuszczona, a obok stoi, co robi, co zmierzono i na czym; wiersz bez nazwy należy do pomysłu
nad nim. **Nie dodawaj wierszy do siebie.** Pochodzą z różnych pomiarów, a niektóre pomysły są częścią innych.
*Odczytane stacje wołające* to łączności z logów, w których znak stacji wołającej był w tekście programu,
najczęściej dlatego, że powtórzyła go stacja na CQ. W kolumnie *O ile* „punkty” to różnica między dwoma wynikami
w procentach (58,7% → 64,9% to +6,2 punktu), a „%” liczy się od wartości sprzed zmiany. Przy błędach i przy czasie
minus oznacza poprawę.

| Pomysł i co robi | Przed → po | O ile | Na czym zmierzono |
|---|---|---|---|
| **Druga opinia.** Drugi dekoder czyta niepewny tekst jeszcze raz, z dźwięku. | odczytane stacje wołające: 58,7%&nbsp;→&nbsp;**64,9%** | +6,2&nbsp;punktu | prawdziwe nagrania |
| | znaki w tekście, których nie ma żadna znana stacja (na godzinę jednego sygnału, w nadaniach czytanych drugi raz): 72,75&nbsp;→&nbsp;**49,00** | −33% | prawdziwe nagrania |
| **Zgubiona pierwsza litera.** `L1ABC` znów staje się `DL1ABC`, gdy zgadzają się lista znaków, język i ślad w dźwięku. | odczytane stacje wołające, z&nbsp;2902: 2062&nbsp;→&nbsp;**2070** | +0,4% | prawdziwe nagrania |
| **Znaki słyszane niedawno.** Stacja, która była tu przed minutą, jest bardziej prawdopodobna niż podobna, której nie było. | odczytane stacje wołające, z&nbsp;2902: 2070&nbsp;→&nbsp;**2091** | +1,0% | prawdziwe nagrania |
| | znaki z listy, których nie potwierdzają ani logi, ani Reverse Beacon Network: 330&nbsp;→&nbsp;**196** | −41% | prawdziwe nagrania |
| **Sklejone słowa.** `OK1XYZ5NN14` rozdziela się na `OK1XYZ 5NN14`. | odczytane stacje wołające, z&nbsp;2890: 2094&nbsp;→&nbsp;**2100** | +0,3% | prawdziwe nagrania |
| **Znaki ze zwykłego ruchu.** 11 230 znaków, których nie znają programy zawodnicze, i to, jak często każdy nadaje. | miejsca, w których znak stacji jest dobry: 70,4%&nbsp;→&nbsp;**76,0%** | +5,6&nbsp;punktu | prawdziwe nagrania |
| **Znaki podane w rozmowie.** Znak, który pada znowu, jest bardziej prawdopodobny, jego zła kopia staje się znakiem podanym wcześniej, a znak rozcięty przez wolną rękę (`SP 9XYZ`) jest znowu jednym słowem. | miejsca, w których znak stacji jest dobry: 76,5%&nbsp;→&nbsp;**79,5%** | +3,0&nbsp;punktu | prawdziwe nagrania |
| **Znaki z całego roku i słowa słyszane w całości.** 41 018 znaków, których nie znają programy zawodnicze; ostatnie słowo części tekstu czeka na resztę; program pamięta też znak spoza list. | miejsca, w których znak stacji jest dobry: 80,8%&nbsp;→&nbsp;**84,3%** | +3,5&nbsp;punktu | prawdziwe nagrania |
| **Stacja tuż obok Twojej** znika z dźwięku, zanim druga opinia zacznie czytać. | złe znaki, gdy nadają obie naraz, 8–35 Hz od siebie: 5921&nbsp;→&nbsp;**1460** | −75% | symulacja |
| **Druga opinia w rozmowach.** Wie, jak rozmawiają krótkofalowcy, i czyta też to, co nadano kluczem sztorcowym albo bugiem, gdzie odstępy są często błędne. | błędne litery przy nadawaniu ręcznym: 8,44%&nbsp;→&nbsp;**2,43%** | −71% | symulacja |
| | błędne litery przy kluczu elektronicznym: 2,24%&nbsp;→&nbsp;**0,29%** | −87% | symulacja |
| **Poprawiaj na bieżąco.** Rozmowa poprawia się już w trakcie nadawania. | słowa odczytane bezbłędnie, nadawanie ręczne: 53,60%&nbsp;→&nbsp;**62,76%** | +9,2&nbsp;punktu | symulacja, sieć v6 |
| **Lepszy model rozmowy.** Program więcej wie o tym, jak rozmawiają krótkofalowcy. | słowa odczytane bezbłędnie, nadawanie ręczne: 74,85%&nbsp;→&nbsp;**76,01%** | +1,2&nbsp;punktu | symulacja |
| **Nowsza sieć neuronowa** (v7). Uczyła się na tekstach z wieloma krótkimi słowami (`I`, `AM`, `IT IS`), po których stara często gubiła odstęp. | słowa odczytane bezbłędnie, nadawanie ręczne: 63,5%&nbsp;→&nbsp;**79,8%** | +16,3&nbsp;punktu | symulacja |
| | odczytane znaki ze spotów, 40&nbsp;430 przypadków (zapisano tylko różnicę) | +0,18&nbsp;punktu | prawdziwe nagrania |
| **Szybsza druga opinia.** Ten sam odczyt przy mniejszej pracy procesora. | jeden rdzeń procesora, na 10 s nadawania: 1,81&nbsp;s&nbsp;→&nbsp;**0,11&nbsp;s** | −94% | symulacja |
| **RTTY w zanikach.** Odczyt śledzi poziom każdego z dwóch tonów. | znaki odczytane w wolnych zanikach selektywnych: 44,6%&nbsp;→&nbsp;**55,3%** | +10,7&nbsp;punktu | symulacja |
| **RTTY poprawiane po końcu nadania** (na próbę, domyślnie wyłączone). | odczytane wymiany z zawodów: 38,91%&nbsp;→&nbsp;**53,97%** | +15,1&nbsp;punktu | symulacja |
| **RTTY w trybie Pasmo odbiornika SDR**: właściwa polaryzacja i krótkie nadania. | stacje odczytane choć raz, z&nbsp;94: 0&nbsp;→&nbsp;**41** | +41&nbsp;stacji | symulacja |
| **Czytanie wołających DX-a**, 32 naraz zamiast 8. | odczytana stacja, której DX odpowiedział: 57,6%&nbsp;→&nbsp;**86,7%** | +29,1&nbsp;punktu | symulacja |
| **Lista znaków** czeka na drugą opinię. | potwierdzone pozycje na liście: 3279&nbsp;→&nbsp;**4399** | +34% | prawdziwe nagrania |
| | niepewne pozycje na liście: 4022&nbsp;→&nbsp;**2217** | −45% | prawdziwe nagrania |
| **Karta wymiany** bierze drugą opinię. | łączności, przy których stał na niej właściwy znak, z&nbsp;3780 z logów: 1686&nbsp;→&nbsp;**2197** | +30% | prawdziwe nagrania |
| | niepotwierdzone znaki na karcie: 1248&nbsp;→&nbsp;**565** | −55% | prawdziwe nagrania |
| **Spoty dla loggera** czekają na drugą opinię. | różne potwierdzone znaki: 624&nbsp;→&nbsp;**792** | +27% | prawdziwe nagrania |
| | różne niepotwierdzone znaki: 109&nbsp;→&nbsp;**83** | −24% | prawdziwe nagrania |
| **Alarm własnego znaku** dzwoni jeszcze raz, gdy znak ma dopiero druga opinia. | łączności, w których zadzwonił dokładnie na ten znak, z&nbsp;3779: 2194&nbsp;→&nbsp;**2560** | +17% | prawdziwe nagrania |

Wiersze o liście, karcie, spotach i alarmie policzono na jednej czwartej sygnałów z dwóch półgodzinnych nagrań z
zawodów CW: 100 kHz pasma 40 m i 100 kHz pasma 20 m. *Potwierdzony* znaczy tam: znak jest na liście
znanych znaków albo stacja była tego dnia na paśmie, co widać w publicznych logach zawodów. *Niepewna pozycja* to taka,
którą lista pokazuje, a której nic nie potwierdza: cały znak albo znak z `?`. W pomiarze alarmu rolę operatora grały po
kolei stacje z logów.

Pełne tabele według pasm i siły sygnału, sposób pomiaru i to, czego jeszcze nie zmierzono (po angielsku):
[How it reads CW, and what each idea gave](guide/how-it-reads.md).

## Co potrafi

Dwa niezależne wybory na górnym pasku: **co dekodować** (Jeden / Wiele / RTTY) oraz **jak pracujesz**
(Ragchew / Contest / DX / Nauka).

| | Co robi | Do czego |
|---|---|---|
| **Jeden** | Dekoduje sygnał na ustawionej częstotliwości. Stroisz się kliknięciem na waterfallu albo strzałkami; automatyczne dostrajanie (AFC) podąża za niewielkim dryfem. | Codzienna praca, jedno QSO naraz |
| **Wiele** | Znajduje każdy sygnał CW w odbieranym paśmie i daje mu osobny kanał (domyślnie do 16, najwyżej 32), z częstotliwością, prędkością i tekstem. | Obserwowanie fragmentu pasma; tryb pomocniczy |
| **RTTY** | Odbiera RTTY (ITA2): 45,45, 50 lub 75 bodów, odstęp tonów od 85 do 850 Hz, normalnie lub odwrotnie. | Zawody RTTY i nasłuch |
| **Ragchew** | Zapis rozmowy podzielony na nadania; notatnik QSO (imię, QTH, RST, radio, moc, antena, pogoda, wiek) wypełniony z tekstu. | Rozmowy |
| **Contest** | Karta wymiany ze znakiem, RST i strefą, numerem kolejnym albo innym polem; Radar zawodów; następne stacje; katalog 83 zawodów. | Zawody, obok loggera |
| **DX** | Karta DX: kiedy wołać, z kim DX już pracował, ile robi QSO na godzinę i gdzie słucha. | Wyprawy i pile-upy |
| **Nauka** | Dekoder jako klucz odpowiedzi: tekst jest ukryty przez czas, który ustawisz. Wymaga wejścia na żywo. | Nauka czytania CW z pasma |

- **Nie ustawiasz prędkości.** Program jest przygotowany na 8 do 50 WPM, nadawanie ręczne, zaniki, trzaski i
  sąsiednie stacje.
- **Alarm własnego znaku.** Pasek (i dźwięk, jeśli chcesz), gdy słychać Twój znak, coś różniącego się od niego
  o jeden znak albo fragment typu `SP9?`. Możesz też obserwować inne znaki, na przykład wyprawę DX.
- **Kontekst, który zaznacza poprawki.** Kilka sekund po pierwszym odczycie model językowy i baza znaków Super Check Partial mogą
  poprawić tekst. Poprawione litery i cyfry są podkreślone, a oryginalny odczyt takiego słowa widać po najechaniu myszą.
- **Pokazuje, na ile jest pewny.** Niepewne litery są szare, nieczytelne zamieniają się w `?`, a drugi wybór dekodera
  może stać obok litery.
- **Lekki dla komputera.** Nie potrzebuje karty graficznej: pierwszy odczyt zajmuje poniżej 1% jednego rdzenia
  procesora na sygnał. Druga opinia pracuje tylko wtedy, gdy program nie jest pewien.
- **Prywatny z założenia.** Dźwięk i tekst nie opuszczają Twojego komputera. Program na Windows rozmawia tylko z
  tym, co sam do niego podłączysz: z loggerem, radiem i odbiornikiem SDR.
- **Zawsze wiesz, co robi.** Pierwszy element paska stanu mówi to jednym słowem i jednym symbolem.
- **16 języków interfejsu**, motywy ciemny, jasny, nocny i wysokiego kontrastu, paleta przyjazna osobom z
  zaburzeniami widzenia barw, dziesięć wyglądów waterfalla i pełna obsługa z klawiatury.

<p align="center"><img src="assets/screenshots/web-status-light.png" alt="Pasek stanu mówi jednym słowem i symbolem, czy program odbiera, czeka na sygnał, czy jest przesterowany" width="860"><br><sub>Odbiór, czekanie na sygnał, przesterowanie: pierwszy element paska stanu.</sub></p>

Więcej o trybach i o tym, do czego służy każda opcja (po angielsku): [Modes and work areas](guide/modes.md).

## Wypróbuj w przeglądarce

Wersja w przeglądarce to ten sam dekoder (Rust skompilowany do WebAssembly) z takim
samym interfejsem jak program na Windows. Nic się nie instaluje, a dźwięk i odczytany tekst
zostają w Twojej przeglądarce. Strona anonimowo liczy wejścia i uruchomienia dekodera (PostHog, serwery w UE, bez ciasteczek); wyłączysz to w Ustawieniach, na karcie Sesja.
Program dla Windows nie wysyła statystyk. Po pierwszej wizycie działa też bez internetu, z kontekstem i drugą opinią.

<p align="center"><img src="assets/screenshots/web-ragchew-light.png" alt="Wersja w przeglądarce w obszarze Ragchew, jasny motyw" width="760"></p>

**[Otwórz Modern CW Decoder w przeglądarce](https://sp9eps.github.io/modern-cw-decoder/)**

Krótki opis, który możesz komuś wysłać: [Dekoder CW dla krótkofalowców](https://sp9eps.github.io/modern-cw-decoder/dekoder-cw/).

Użyj Chrome lub Edge na komputerze. Podaj dźwięk z radia na wejście mikrofonowe albo otwórz plik WAV. To, co
wymaga bezpośredniego połączenia z innymi programami, jest tylko w programie na Windows: przestrajanie radia na
następną stację, dane z N1MM, SDR w tle i obraz całego pasma. Strona potrafi wysyłać tekst do N1MM, a z małym
programem pomocniczym zna też częstotliwość Twojego radia.

Strona ma też układ na telefon (okno do 600 px szerokości): większe pola dotykowe, ustawienia
pod przyciskiem z zębatką i pasek stanu zawijany do drugiego wiersza.

<p align="center"><img src="assets/screenshots/web-phone-light.png" alt="Wersja w przeglądarce na telefonie (390 na 844 px): duże przyciski, obszary, waterfall i zdekodowany tekst" width="300"></p>

## Program na Windows

Program (`cw-app.exe`) to natywna aplikacja dla 64-bitowego Windows. Słucha dowolnego
wejścia karty dźwiękowej (dźwięk z radia, kodek USB albo wirtualny kabel audio) i potrafi
też dekodować pliki WAV: przeciągnij plik na okno.

**[Pobierz dla Windows](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)**: rozpakuj archiwum i uruchom `cw-app.exe`. W
archiwum jest program, narzędzie wiersza poleceń `cw-cli.exe`, model i pliki z danymi.
Możesz też [zbudować go samodzielnie](guide/building.md).

**Nie masz SDR? Weź `modern-cw-decoder-<wersja>-windows-x64.zip`** i pomiń tabelę (`<wersja>` to numer wydania, na przykład 0.0.8).

| Masz SDR i chcesz | Plik |
|---|---|
| program, a odbiornik to RTL-SDR, Airspy, Airspy HF+, SDRplay albo RX888 | `modern-cw-decoder-<wersja>-windows-x64-sdr.zip`: ten sam program z bibliotekami SDR w środku (do SDRplay instalujesz jeszcze API producenta) |
| program, a odbiornik jest inny (na przykład HackRF) | `modern-cw-decoder-<wersja>-windows-x64.zip`; SoapySDR i sterownik instalujesz osobno |
| wersję w przeglądarce, a odbiornik jest z pierwszego wiersza | `modern-cw-decoder-<wersja>-windows-x64-web-bridge.zip`: sam most między SDR a stroną |

Obie paczki SDR są nowe. Program sprawdzono na Windows z odbiornikiem SDRplay RSP1A; pozostałych odbiorników i paczki z samym mostem jeszcze nie. Kolejne kroki (po angielsku): [SDR](guide/sdr.md).

Przy aktualizacji rozpakuj nowe archiwum i używaj całego nowego katalogu, nie samego `cw-app.exe`: nowa
wersja może mieć nowe pliki modelu i danych. Ustawienia są osobno, w `%APPDATA%\ModernCwDecoder`. Nazwy plików ZIP
i katalogi w środku są nowe od wersji 0.0.7; stary katalog możesz zastąpić nowym (przy RX888
[najpierw przenieś plik z firmware](tools/windows-sdr.md#rx888-and-rx888-mkii), opis po angielsku).

### Szybki start

1. [Pobierz](https://github.com/SP9EPS/modern-cw-decoder/releases/latest) `modern-cw-decoder-<wersja>-windows-x64.zip`, rozpakuj i uruchom `cw-app.exe`.
   Windows może ostrzec, że nie zna wydawcy, bo program nie ma podpisu cyfrowego:
   [dlaczego i jak sprawdzić plik (po angielsku)](guide/faq.md#why-does-windows-warn-me-when-i-start-it).
2. Samouczek przy pierwszym uruchomieniu pyta o Twój znak (do alarmu; możesz pominąć)
   i o wejście dźwięku. Naciśnij **Sprawdź poziom** i trzymaj szczyty poniżej −6 dBFS.
3. Wybierz obszar pracy na górnym pasku: **Ragchew**, **Contest**, **DX** lub **Nauka** (Ctrl+1/2/3/4).
4. Naciśnij **Start** (Ctrl+Shift+Enter). W trybie **Jeden** kliknij sygnał na waterfallu,
   aby się na niego nastroić.
5. Czytaj zapis. Kliknij znak, aby go skopiować.

Wskazówki dla radia: filtr CW od około 500 Hz do 2,4 kHz, szybkie AGC albo AGC wyłączone i
brak przesterowania. Pasek stanu powie, gdy poziom jest za niski albo za wysoki.

## Zrzuty ekranu

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-dx-light.png" alt="Obszar DX w jasnym motywie: karta DX z miejscem nasłuchu, tempem i zrobionymi stacjami oraz podświetlony własny znak operatora"></td>
    <td width="50%"><img src="assets/screenshots/app-ragchew-light.png" alt="Obszar Ragchew w jasnym motywie: zapis rozmowy i automatyczny notatnik QSO"></td>
  </tr>
  <tr>
    <td align="center"><b>DX</b>: z kim pracuje stacja DX, gdzie słucha, i podświetlony Twój znak</td>
    <td align="center"><b>Ragchew</b>: czytelny zapis rozmowy i notatnik QSO wypełniony za Ciebie</td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-rtty-light.png" alt="Tryb RTTY w jasnym motywie: tony mark i space na waterfallu oraz zdekodowany tekst"></td>
    <td width="50%"><img src="assets/screenshots/web-contest-light.png" alt="Wersja w przeglądarce w obszarze Contest, jasny motyw"></td>
  </tr>
  <tr>
    <td align="center"><b>RTTY</b>: to samo okno dla sygnałów dalekopisowych</td>
    <td align="center"><b>Wersja w przeglądarce</b>: ten sam interfejs w karcie przeglądarki</td>
  </tr>
</table>

**Jasny czy ciemny ekran?** Obie wersje startują w ciemnym motywie, takim jak niżej. Większość zrzutów w tym
dokumencie pokazuje jasny. Motyw wybierasz w Ustawieniach, karta **Wygląd**.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-contest-dark.png" alt="Obszar Contest programu na Windows w ciemnym motywie"></td>
    <td width="50%"><img src="assets/screenshots/web-contest-dark.png" alt="Wersja w przeglądarce w ciemnym motywie"></td>
  </tr>
</table>

## Nauka: ćwicz czytanie CW na żywym paśmie

Czwarty obszar pracy (Ctrl+4; w przeglądarce Alt+4) ćwiczy ucho na **prawdziwych stacjach, które
nadają właśnie teraz**, a nie na wygenerowanym tekście. Słuchasz i próbujesz czytać sam, a tekst
dekodera pokazuje się dopiero po krótkim opóźnieniu, więc działa jak klucz odpowiedzi. Nic nie
wpisujesz i Twoje wyniki nie są zapisywane. Potrzebne jest wejście na żywo (karta dźwiękowa). Używaj
słuchawek: przy głośnikach mikrofon słyszy dźwięk i sprzęga.

Są **trzy sposoby ćwiczenia**, wybierane opóźnieniem odsłaniania (`[` i `]`):

1. **Słowa.** Tekst stacji pojawia się o słowo za Twoim uchem: najpierw czytasz, potem sprawdzasz.
2. **Znaki.** Tak samo, ale tylko o kilka liter: sprawdzasz szybciej i dokładniej.
3. **Ślepy.** Nic się nie pokazuje, dopóki nie naciśniesz `R`: zapisuj na kartce albo w głowie, a potem odkryj całość.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-learn-light.png" alt="Obszar Nauka w programie na Windows: opóźnienie odsłaniania, pomoce, rząd powtórek z Farnsworthem i pasek kropek i kresek"></td>
    <td width="50%"><img src="assets/screenshots/web-learn-light.png" alt="Obszar Nauka w wersji w przeglądarce: pod tekstem rząd powtórek i prędkości, obok karta Dźwięk z ustawieniem Farnswortha"></td>
  </tr>
  <tr>
    <td align="center"><b>Program na Windows</b>: rząd powtórek, tempa i Farnswortha</td>
    <td align="center"><b>Wersja w przeglądarce</b>: to samo, a Farnsworth jest na karcie po prawej</td>
  </tr>
</table>

- **Powtórka i pętla** ostatnich 5 minut: 5, 10 albo 20 sekund, od ostatniego słowa albo fragment w kółko.
  Tekst idzie za dźwiękiem.
- **Zwolnienie** powtórki do 75, 50 lub 35% **bez zmiany wysokości tonu** albo wydłużenie samych przerw
  (**Farnsworth**).
- **Własny ton:** każda stacja na tym samym, wygodnym tonie, przez wąski filtr.
- **Karta Stacje** ze światłem (zielone, żółte, czerwone) względem Twojego poziomu: początkujący 10, średni 18,
  zaawansowany 28 WPM. Tekstu nigdy nie pokazuje.
- **Pomoce** na osobnych przełącznikach: kropki i kreski, objaśnienia skrótów i kodów Q po najechaniu myszą, skąd
  nadaje stacja, i **quiz ze znaków**.

Wszystkie kroki są w [podręczniku](guide/features.pl.md#nauka-ćwicz-czytanie-cw-na-żywym-paśmie).

## Radar zawodów i następne stacje

W obszarze **Contest** karta **Następne stacje** podaje do trzech stacji, które możesz zawołać, z siłą sygnału i tym, co
każda z nich robi. Klawisze `N`, `F`, `K`, `H` i `B`: następna, przypnij, pomiń, słuchaj i cofnij. W programie na Windows,
gdy włączysz **Kliknięcie może stroić radio** (Ustawienia, **Radio**), `Ctrl+Enter` przestraja radio na tę stację przez
Hamlib, flrig albo N1MM. Potem jedna linia mówi, kto tam jest: stacja, o którą chodziło, inna albo „nic nie odczytano”.
`Ctrl+R` wraca na poprzednie miejsce.

Niżej **Radar** pokazuje stacje w odbieranym wycinku (do 40) jako pinezki na osi częstotliwości i jako listę, z **fazą**
ostatniego nadania: CQ, wymiana, prośba o powtórzenie (`AGN`, `?`, `QRZ?`) albo prawdopodobny koniec (`TU`, `73`). Przy każdej
fazie jest napisane, czy to fakt (ze słów), czy przypuszczenie.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-radar-light.png" alt="Radar zawodów: stacje na swoich częstotliwościach, oznaczenia następnych stacji i karta pierwszej z nich: co stacja teraz robi, jej tempo i siła"></td>
    <td width="50%"><img src="assets/screenshots/app-radar-light.png" alt="Karta Radar w programie na Windows w trybie Wiele"></td>
  </tr>
  <tr>
    <td align="center"><b>Wersja w przeglądarce</b>: następne stacje i Radar</td>
    <td align="center"><b>Program na Windows</b>: karta Radar w trybie Wiele</td>
  </tr>
</table>

- **Twoja strategia.** Ustaw własne tempo i wybierz *łatwą łączność*, *szybką łączność* albo *małą konkurencję*: według
  tego układa się kolejność stacji. To Twoje preferencje, **nie szansa na łączność**.
- **[Magiczne zaznaczenie](guide/features.pl.md#magiczne-zaznaczenie-i-lupa)** (`Z`).
  Zaznacz fragment, odsłuchaj go przefiltrowany i wolniej i każ przeczytać go jeszcze raz.
- **[RTTY też](guide/features.pl.md#zawody-rtty).** Radar, fazy i znaczki przy znakach działają w RTTY. W **CQ WW RTTY**
  karta wymiany czyta po strefie także stan lub prowincję.

**Regulaminy zawodów.** Używanie dekodera CW może zmienić Twoją kategorię, a dekodowanie wielu sygnałów naraz w niektórych
zawodach liczy się jako dekoder wielokanałowy. Program pokazuje, co wie o regulaminie wybranych zawodów, ale zawsze sprawdź
aktualny regulamin samodzielnie.

## Widoki waterfalla

Waterfall służy tylko do oglądania: cokolwiek tu zmienisz, dekodowanie zostaje takie samo.

- **Pionowy albo poziomy.** Pionowy to klasyczny waterfall: częstotliwość w poprzek, czas płynie w dół. Poziomy obraca go o
  90 stopni: czas płynie od prawej do lewej, jak na taśmie rejestratora.
- **Litery na sygnałach.** To, co program odczytał, stoi na obrazie, przy sygnale, z którego pochodzi. Kliknięcie znaku na
  obrazie działa na jego stację.
- **[Dziesięć wyglądów](guide/features.pl.md#waterfall-widoki-i-wyglądy):** Klasyk (domyślny), Lód, Żar, Neon, Bursztyn CRT,
  Zielony fosfor, Viridis, Zorza, Papier (jasne tło, ciemny tusz) i Grzbiety (linia profilu na każdy wiersz).
- **Automatyczny zakres** trzyma szum w ciemności, a sygnały na wierzchu, niezależnie od wzmocnienia odbiornika. Gotowe
  zestawy (**Spokojna**, **Żywa**, **Retro CRT**) ustawiają ruch obrazu jednym kliknięciem.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-wf-vertical.png" alt="Pionowy waterfall: częstotliwość w poprzek, czas w dół, odczytane słowa obok sygnałów"></td>
    <td width="50%"><img src="assets/screenshots/web-wf-horizontal.png" alt="Poziomy waterfall: czas od prawej do lewej, odczytane litery na sygnałach"></td>
  </tr>
  <tr>
    <td align="center"><b>Pionowy</b>: słowa obok sygnału</td>
    <td align="center"><b>Poziomy</b>: litery na sygnale</td>
  </tr>
</table>

Program na Windows ma te same widoki i ustawienia; tu poziomy waterfall w obszarze Contest:

<p align="center"><img src="assets/screenshots/app-wf-horizontal.png" alt="Program na Windows z poziomym waterfallem w obszarze Contest, tryb Wiele z kartą na każdy kanał" width="860"></p>

## Tryb paska

Naciśnij **Pasek** (Ctrl+.), by zwinąć program do wąskiego paska z najnowszymi słowami, prędkością i poziomem sygnału. Ustaw go
tuż nad albo pod oknem wpisu loggera i pracuj dalej; ten sam skrót przywraca pełne okno. W programie na Windows pasek jest zawsze
na wierzchu innych okien. W Chrome i Edge otwiera się jako osobne małe okno, które też zostaje na wierzchu; w innych
przeglądarkach strona zwija się w pasek na miejscu.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-bar.png" alt="Program na Windows jako wąski pasek zawsze na wierzchu"></td>
    <td width="50%"><img src="assets/screenshots/web-bar.png" alt="Wersja w przeglądarce jako pasek"></td>
  </tr>
  <tr>
    <td align="center"><b>Program na Windows</b>: zawsze na wierzchu</td>
    <td align="center"><b>Wersja w przeglądarce</b>: ten sam pasek</td>
  </tr>
</table>

## Przyjazny dla loggera

Dekodowanie to tylko połowa pracy: znak musi jeszcze trafić do logu.

- **Kliknij znak, aby go skopiować**, w tekście, na liście **Znaki wywoławcze** albo na karcie. Pasek stanu mówi
  `skopiowano DL1ABC`; potem wklej go w loggerze. **Ctrl+Shift+C** kopiuje najnowszy znak bez myszy.
- **Karta wymiany** trzyma osobno stację na CQ i wołającą, ze znakiem, RST i strefą albo numerem kolejnym dużym pismem;
  kliknięcie pola je kopiuje. Strefa niepasująca do kraju znaku jest oznaczona.

<table>
  <tr>
    <td width="65%"><img src="assets/screenshots/web-click-copies.png" alt="Kliknięcie znaku DL1ABC na liście znaków: pasek stanu pokazuje, że znak jest skopiowany"></td>
    <td width="35%"><img src="assets/screenshots/web-card-exchange.png" alt="Karta wymiany: stacja na CQ i stacja wołająca, każda ze znakiem, raportem i strefą"></td>
  </tr>
  <tr>
    <td align="center"><b>Jedno kliknięcie</b> i znak jest w schowku</td>
    <td align="center"><b>Karta wymiany</b>: znak, raport i strefa każdej stacji</td>
  </tr>
</table>

### N1MM Logger+

Oba programy mogą rozmawiać w dwie strony:

- **Tekst do N1MM.** Odczytany tekst pojawia się w oknie **CW Reader** w N1MM, przez parę wirtualnych portów szeregowych (na
  przykład com0com). Działa w programie na Windows i w wersji w przeglądarce (Chrome lub Edge), w trybie **Jeden**.
- **Dane z N1MM** (program na Windows, domyślnie wyłączone). Logger mówi dekoderowi, na jakiej częstotliwości stoi radio, kiedy
  nadaje, jaki masz znak, jakie to zawody i jakie łączności zapisałeś. Stacje już zrobione dostają oznaczenie `B4`, a karta
  wymiany zamyka się, gdy łączność jest w logu.

Dekoder nie kluczuje radia i niczego nie zmienia w Twoim logu. Krok po kroku: [podręcznik](guide/features.pl.md#n1mm-logger-i-port-tnc).

## 16 języków

Cały interfejs, razem z samouczkiem i podpowiedziami, jest w 16 językach: angielskim,
polskim, niemieckim, francuskim, hiszpańskim, włoskim, portugalskim (Portugalia i
Brazylia), niderlandzkim, szwedzkim, czeskim, ukraińskim, rosyjskim, chińskim, japońskim
i koreańskim. Wybierasz go w Ustawieniach, na karcie **Wygląd**; program na Windows przy
pierwszym starcie sam wybiera język systemu.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-lang-pl.png" alt="Wersja w przeglądarce po polsku"></td>
    <td width="50%"><img src="assets/screenshots/web-lang-de.png" alt="Wersja w przeglądarce po niemiecku"></td>
  </tr>
  <tr>
    <td align="center"><b>Polski</b></td>
    <td align="center"><b>Deutsch</b></td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-lang-ja.png" alt="Wersja w przeglądarce po japońsku"></td>
    <td width="50%"><img src="assets/screenshots/web-lang-ru.png" alt="Wersja w przeglądarce po rosyjsku"></td>
  </tr>
  <tr>
    <td align="center"><b>日本語</b></td>
    <td align="center"><b>Русский</b></td>
  </tr>
</table>

## Jak to zbudowano

Dekoder jest napisany w Ruście: przetwarzanie sygnału, sieć neuronowa, model językowy i logika
znaków dla kontekstu, druga opinia i okno programu. Ten sam rdzeń działa w programie na Windows
i, skompilowany do WebAssembly, w przeglądarce. Nie potrzeba Pythona ani karty graficznej.

Model Machine Learning uczy się na **symulatorze CW**, który produkuje miliony różnych
nagrań: nadawanie maszynowe i ręczne (klucz sztorcowy, bug, manipulator), 8 do 50 WPM, szum,
zaniki, trzaski, sąsiednie stacje oraz filtr i AGC odbiornika. Do każdego nagrania jest
dokładny zapis tekstu, więc model uczy się z prawdy, nigdy z własnych domysłów. Jest mały, ma
około 0,57 miliona parametrów: to bardzo zwarte „ucho” wytrenowane na wielu przykładach.

Druga opinia działa odwrotnie. Jej dekodera nikt nie uczył na dźwiękach: wie, jak powstaje CW, i
szuka tekstu, który brzmiałby najbardziej podobnie do tego, co odebrano.

Dowodem jest prawdziwe pasmo. Autor nagrał weekend zawodów CW na kilku pasmach szerokopasmowym
odbiornikiem SDR. Na tych nagraniach sprawdza się sieć neuronową i drugą opinię, względem
publicznych logów zawodów i spotów Reverse Beacon Network, a progi, które muszą spełnić, zapisuje
się przed każdym pomiarem.

Jak każdy dekoder, najlepiej czyta wyraźne sygnały: sprawdzaj znaki i wymiany, na których
Ci zależy.

## FAQ

<details>
<summary><b>Nic się nie dekoduje. Co sprawdzić?</b></summary>

1. **Czy jest dźwięk?** Gdy na dole okna stoi „brak dźwięku, sprawdź wejście”, wybierz inne wejście: Ustawienia, karta **Dźwięk**.
   Przy „poziom: za cicho” zwiększ poziom wyjścia radia albo wejścia karty dźwiękowej.
2. **Czy dekoder słucha tam, gdzie jest sygnał?** W trybie **Jeden** czyta jeden sygnał, ten pod kreską na waterfallu.
   Kliknij jasny ślad na waterfallu. Tryb **Wiele** czyta wszystkie naraz.
3. **Czy to CW?** RTTY ma własny tryb (Ctrl+Y). FT8 i mowy program nie czyta.
</details>

<details>
<summary><b>Czy nadaje albo kluczuje moje radio?</b></summary>

Nie. Program tylko odbiera i nigdy nie kluczuje radia. Może je przestroić, ale tylko gdy na to pozwolisz w ustawieniach i
tylko po naciśnięciu klawisza albo wyborze z menu.
</details>

<details>
<summary><b>Jakie radia działają?</b></summary>

Każde, z którego dźwięk dociera do komputera: przez wejście karty dźwiękowej, wbudowany kodek
USB albo wirtualny kabel audio. Program odbiera też SDR wprost, w trybach
Odbiornik i Pasmo; który plik do tego pobrać, mówi opis po angielsku: [SDR](guide/sdr.md). Częstotliwość radia zna i przestraja je przez Hamlib
(`rigctld`), flrig albo N1MM Logger+.
</details>

<details>
<summary><b>Dlaczego słowo zmieniło się po kilku sekundach?</b></summary>

Co kilka sekund, jeszcze w trakcie nadawania, kontekst poprawia to, co nie pasuje, a drugi dekoder czyta niepewny tekst
jeszcze raz z dźwięku (**Druga opinia**). Zmienione litery i cyfry są podkreślone; najedź na nie myszą, a zobaczysz pierwszy
odczyt. Przełączniki są w Ustawieniach, karta **Kontekst**. Więcej: [podręcznik](guide/features.pl.md#druga-opinia).
</details>

<details>
<summary><b>Czy mogę go użyć w zawodach?</b></summary>

To zależy od regulaminu. W niektórych zawodach dekoder CW oznacza kategorię Assisted, dekodowanie wielu
sygnałów naraz bywa zabronione poza kategorią Unlimited, a kilka zawodów w ogóle nie pozwala na dekoder. Program
pokazuje, co wie, ale liczy się aktualny regulamin.
</details>

Więcej pytań (po angielsku): [FAQ](guide/faq.md).

## Zgłoś problem

Złe dekodowanie to najbardziej przydatne zgłoszenie, jakie możesz wysłać. Proszę,
[otwórz zgłoszenie (issue)](https://github.com/SP9EPS/modern-cw-decoder/issues) i dołącz:

- **krótkie nagranie** (WAV, 10 do 60 sekund) sygnału, który został odczytany źle, oraz
  to, co naprawdę nadano, jeśli wiesz. Wskazówka: **Ctrl+B** oznacza w dzienniku sesji ostatnie 15 sekund
  jako zły odczyt, a przycisk **Nagraj** zapisuje dźwięk z wejścia;
- **wersję** (Ustawienia, O programie; albo `cw-cli --version`) i to, czy był to program na
  Windows, czy wersja w przeglądarce (i jaka przeglądarka);
- swoje **ustawienia**: obszar pracy, Jeden / Wiele / RTTY, dekoder, kontekst i druga opinia włączone lub nie;
- radio, ustawienia filtra i AGC oraz pasmo i rodzaj emisji.

Nagrania innych stacji to ich transmisje: udostępniaj tylko krótkie fragmenty i tylko to,
co chcesz udostępnić.

## Współtworzenie

Pomysły, zgłoszenia błędów i pull requesty są mile widziane. Przed większą zmianą otwórz
zgłoszenie (issue), żebyśmy mogli porozmawiać. Kontrole do uruchomienia przed pull
requestem są wymienione w [Building](guide/building.md#checks).
Zobacz też [CONTRIBUTING.pl.md](CONTRIBUTING.pl.md), w tym jak poprawić tłumaczenie.

## Podziękowania

- **Super Check Partial** ([supercheckpartial.com](https://supercheckpartial.com)): baza
  znaków (`MASTER.SCP`) używana do kontekstu i sprawdzania znaków. Jest pobierana przy
  budowaniu programu i nie należy do tego repozytorium.
- **Reverse Beacon Network** ([reversebeacon.net](https://www.reversebeacon.net)): dane
  RBN posłużyły przy tworzeniu dekodera, do oceny i strojenia go na prawdziwych
  nagraniach z pasma. Z jej spotów z okresu 14 grudnia 2025 – 25 listopada 2026 powstała
  lista znaków ze zwykłego ruchu (`databases/active-calls.txt`).
- Pliki krajów **cty.dat** autorstwa AD1C (licencja w `databases/cty-LICENSE.txt`).
- Lista angielskich słów **SCOWL** (poziomy do 60; Kevin Atkinson i źródła wymienione w licencji; zmieniona, zob. nagłówek) do premii za słowa w „Poprawiaj na bieżąco” (licencja w `databases/scowl-LICENSE.txt`, dołączana obok listy).
- Zbudowany z użyciem [Rust](https://www.rust-lang.org), [tract](https://github.com/sonos/tract),
  [egui/eframe](https://github.com/emilk/egui) i [cpal](https://github.com/RustAudio/cpal)
  oraz wielu innych bibliotek open source.

Autor: **SP9EPS** ([QRZ.com](https://www.qrz.com/db/SP9EPS)).

## Licencja

Kod i model: [Apache License 2.0](LICENSE). Model jest dystrybuowany jako
`models/v7/modern-cw-model-v7.zip` na tej samej licencji. `MASTER.SCP` i `cty.dat`
mają własne warunki.

<div align="center">

**73 i dobrej kopii!**

</div>
