<div align="center">

[English](README.md) · **Polski**

# Modern CW Decoder

**Dekoder alfabetu Morse'a (CW) oparty na uczeniu maszynowym (Machine Learning), dla krótkofalowców: w przeglądarce, bez instalowania czegokolwiek, oraz jako wersja na Windows, lepiej współpracująca z cudzymi programami i sterowaniem CAT (wkrótce).**

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Download for Windows](https://img.shields.io/badge/download-Windows%20x64-0078D6.svg)](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)
[![Try it in the browser](https://img.shields.io/badge/try%20it-in%20the%20browser-2ea44f.svg)](https://sp9eps.github.io/modern-cw-decoder/)
[![Made with Rust](https://img.shields.io/badge/made%20with-Rust-orange.svg)](https://www.rust-lang.org)
[![WebAssembly](https://img.shields.io/badge/runs%20on-WebAssembly-654FF0.svg)](https://sp9eps.github.io/modern-cw-decoder/)

**[Otwórz w przeglądarce](https://sp9eps.github.io/modern-cw-decoder/)** &nbsp;·&nbsp; **[Pobierz dla Windows](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)**

<img src="assets/screenshots/app-contest-light.png" alt="Modern CW Decoder w obszarze Contest, jasny motyw: zdekodowane wymiany, znaczniki znaków wywoławczych i karta wymiany" width="860">

</div>

**[Podręcznik funkcji ze zrzutami ekranu](guide/features.pl.md)**: każda funkcja krok po kroku.

---

## Po co jeszcze jeden dekoder CW?

Doświadczeni operatorzy nie czytają CW, odmierzając kropki; rozpoznają rytm i kontekst.
Klasyczne dekodery tego nie potrafią. Potrafi to model **Machine Learning** (uczenia
maszynowego): zamiast sztywnych reguł czasowych uczy się z milionów przykładów, jak brzmi
CW, podobnie jak Ty uczyłeś się go ze słuchu. Małe modele działają dziś swobodnie na
zwykłym komputerze, a ten sam program działa natywnie w Windows i w karcie przeglądarki.
Modern CW Decoder powstał z tego pomysłu, z myślą o ragchew, zawodach i pile-upach DX.

**Nowość: tryb Nauka uczy na żywym paśmie, nie na symulacji.** Typowe aplikacje do nauki
odtwarzają wygenerowany tekst. Tryb Nauka (czwarty obszar pracy) pozwala ćwiczyć na
prawdziwych stacjach, które nadają właśnie teraz, z prawdziwym szumem, fadingiem i
prawdziwymi „rękami”, a dekoder pełni rolę klucza odpowiedzi: najpierw czytasz ze słuchu,
a tekst pojawia się dopiero po ustawionym przez Ciebie opóźnieniu.
Zobacz [Nauka](#nauka-ćwicz-czytanie-cw-na-żywym-paśmie).

**Cel projektu to human level performance**: dekodowanie na poziomie wprawnego operatora.
To cel, a nie wynik, którym możemy się dziś chwalić. Oto, co dotąd zmierzono. Na prawdziwych
nagraniach z zawodów dekoder znalazł znak wywoławczy 55,1% stacji wywołujących i 77,3%
stacji CQ z logów (zobacz [Jak dobrze działa](#jak-dobrze-działa)). Na symulowanym dźwięku
robi od 0,0% do 2,1% błędów znaków w wymienionych tam testach. Czego **nie** zmierzono:
bezpośredniego porównania z operatorami, którzy czytają te same nagrania, ani wyników dla
sygnałów na granicy czytelności na prawdziwym paśmie. Do tego czasu traktuj tekst jako
pomoc i sprawdzaj to, co dla Ciebie ważne.

## Tryb Nauka: czytaj CW z prawdziwych stacji, z kluczem odpowiedzi

Nauka to czwarty obszar pracy (Ctrl+4; Alt+4 w przeglądarce). Ćwiczy ucho na **prawdziwych stacjach nadających właśnie teraz**,
a nie na wygenerowanym tekście, a dekoder jest Twoim kluczem odpowiedzi. Ma **trzy sposoby ćwiczenia**, ustawiane opóźnieniem
odsłaniania (`[` i `]`):

1. **Słowa.** Tekst stacji pojawia się o słowo za Twoim uchem: najpierw czytasz, potem sprawdzasz.
2. **Znaki.** Tak samo, ale tylko kilka znaków za uchem: szybsze, ciaśniejsze sprawdzanie.
3. **Na ślepo.** Nic się nie pokazuje, dopóki nie naciśniesz `R`: zapisz na kartce albo w głowie, potem odkryj całość.

Co jeszcze:

- **Powtórka i pętla** ostatnich 5 minut (5, 10 albo 20 sekund, od ostatniego słowa, pętla fragmentu); tekst podąża za dźwiękiem.
- **Zwolnienie** do 75, 50 lub 35 % **bez zmiany wysokości tonu** i odstępy **Farnswortha**.
- **Własny ton:** każda stacja tym samym, wygodnym tonem przez wąski filtr.
- **Karta stacji** z sygnalizacją (zielony, żółty, czerwony) względem Twojego poziomu (początkujący 10, średni 18, zaawansowany 28 WPM); nie pokazuje tekstu.
- **Pomocniki** na osobnych przełącznikach: kropki i kreski, objaśnienia skrótów i kodów Q po najechaniu oraz **quiz ze znaku**.

Pełna lista i uczciwe ograniczenia: [Nauka](#nauka-ćwicz-czytanie-cw-na-żywym-paśmie).

## Najważniejsze cechy

- **Model Machine Learning zamiast zestawu reguł czasowych.** Mała sieć neuronowa
  (około 0,57 miliona parametrów; to bardzo zwarte „ucho” wytrenowane na wielu przykładach) zamienia widmo dźwięku w znaki. Nie
  wymaga ręcznego ustawiania prędkości i jest przygotowana na 8 do 50 WPM, nadawanie
  ręczne, fading, trzaski atmosferyczne i sąsiednie stacje. Na naszym najtrudniejszym
  symulowanym zestawie testowym robi około 10% błędów znaków, a klasyczny dekoder czasowy
  około 73%. Zobacz [Jak dobrze działa](#jak-dobrze-działa).
- **Sprawdzany na prawdziwym paśmie.** Model wybrano na podstawie godzin prawdziwych
  nagrań z zawodów CW, oceniając go względem spotów Reverse Beacon Network.
- **Obszary pracy Ragchew, Contest, DX i Nauka.** Każdy obszar ma kartę boczną dla danego
  rodzaju pracy: notatki z QSO, wymiana zawodowa, rytm stacji DX albo lista stacji, na
  których możesz ćwiczyć.
- **Nauka: ćwicz czytanie CW na żywym paśmie.** Dekoder jest kluczem odpowiedzi: słuchasz
  i próbujesz czytać sam, a tekst pokazuje się dopiero po ustawionym opóźnieniu. Są
  powtórka, pętla, zwolnienie bez zmiany wysokości tonu, własny ton, odstępy Farnswortha
  i quiz ze znakami. Zobacz [Nauka](#nauka-ćwicz-czytanie-cw-na-żywym-paśmie).
- **Radar zawodów.** W zawodach (CW i RTTY) karta wylicza stacje w odbieranym wycinku wraz
  z fazą ich nadania (CQ, wymiana, prośba o powtórzenie, prawdopodobny koniec), a krótka
  kolejka „Następne stacje” podpowiada, kogo posłuchać dalej. To podpowiedzi do czytania:
  nic nie idzie do radia ani do loggera. Zobacz [Radar zawodów](#radar-zawodów-i-następne-stacje).
- **Jeden sygnał, wszystkie sygnały albo RTTY.** Dekoduj sygnał, na który się nastroiłeś,
  wszystkie sygnały w paśmie audio naraz albo przełącz się na RTTY.
- **Alarm własnego znaku.** Pasek (i opcjonalny dźwięk), gdy usłyszysz swój znak, coś
  różniącego się od niego o jeden znak albo fragment typu `SP9?`. Możesz też śledzić
  inne znaki, na przykład wyprawy DX.
- **Kontekst, który nigdy nie ukrywa surowego odczytu.** Po każdej transmisji model
  językowy i baza znaków Super Check Partial mogą poprawić tekst. Poprawione znaki są
  podkreślone, a oryginalny odczyt zawsze widać po najechaniu myszą.
- **Pokazuje, na ile jest pewny.** Niepewne znaki są szare, nieczytelne zamieniają się
  w `?`, a drugi wybór dekodera można pokazać obok znaku.
- **Tekst dla N1MM Logger+.** Zdekodowany tekst trafia do okna CW Reader w N1MM przez
  wirtualny port szeregowy (silnik TNC).
- **Lekki dla komputera.** Nie potrzeba GPU: dekoder neuronowy zużywa poniżej 1% jednego
  rdzenia procesora na sygnał.
- **Prywatny z założenia.** Program na komputer nie łączy się z siecią; wersja w
  przeglądarce przetwarza dźwięk u Ciebie i nigdzie go nie wysyła.
- **Zawsze wiesz, co robi program.** Pierwszy element paska stanu mówi jednym słowem i
  jednym symbolem, czy program jest zatrzymany, odbiera, czeka na sygnał, jest
  przesterowany albo odtwarza plik.
- **16 języków interfejsu**, motywy ciemny, jasny, nocny i wysokiego kontrastu (domyślnie
  wygląd „spokojny”), paleta przyjazna osobom z zaburzeniami widzenia barw, dziesięć
  wyglądów wodospadu i pełna obsługa z klawiatury.

<p align="center"><img src="assets/screenshots/web-status-light.png" alt="Pasek stanu mówi jednym słowem i symbolem, czy program odbiera, czeka na sygnał, czy jest przesterowany" width="860"><br><sub>Odbiór, czekanie na sygnał, przesterowanie: pierwszy element paska stanu.</sub></p>

## Jak dobrze działa

### Na prawdziwych nagraniach z zawodów

Odtworzyliśmy Modern CW Decoder cztery prawdziwe nagrania z zawodów CW (20 m, 10 m i
40 m) i porównaliśmy wynik z dziennikami zawodów: 20 268 zapisanych łączności. Dla każdej
łączności sprawdzaliśmy, czy znak pojawił się w oknie czasowym łączności, w pobliżu
częstotliwości stacji prowadzącej wywołanie (run). Modern CW Decoder pokazuje każde
zdekodowane słowo, więc znak uznajemy za znaleziony, gdy występuje wśród tych słów.

| Prawdziwe nagrania z zawodów, 20 268 zapisanych łączności | Modern CW Decoder (model v6) |
|---|---:|
| Znak **stacji wywołującej** znaleziony | **55,1%** |
| Znak **stacji prowadzącej run** znaleziony | **77,3%** |

### Na audio symulowanym i nagranym

Dekoderowi podano częstotliwość sygnału i użyto ustawień domyślnych.

| Test | Modern CW Decoder (model v6) |
|---|---:|
| Krótkie transmisje w stylu zawodów, symulowane (150 klipów, od −6 do +20 dB, 12 do 45 WPM): błędy znaków | **2,1%** |
| Długie transmisje nadawane ręcznie, symulowane (6 × około 5 min, 0 do +20 dB): błędy znaków | **1,7%** |
| Długie transmisje nadawane maszynowo, symulowane (6 × około 5 min, 0 do +20 dB): błędy znaków | **0,0%** |
| Szum pasma bez sygnału: fałszywe znaki na minutę | **0,5** |
| Prawdziwe nagranie pile-upu (4 stacje, 3,5 min): znaki skopiowane dokładnie | **12** |

## Zrzuty ekranu

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-dx-light.png" alt="Obszar DX w jasnym motywie: karta DX z częstotliwością nasłuchu, tempem i przerobionymi stacjami oraz alarm własnego znaku"></td>
    <td width="50%"><img src="assets/screenshots/app-ragchew-light.png" alt="Obszar Ragchew w jasnym motywie: zapis rozmowy i automatyczne notatki z QSO"></td>
  </tr>
  <tr>
    <td align="center"><b>DX</b>: z kim pracuje stacja DX, gdzie słucha, i alarm własnego znaku</td>
    <td align="center"><b>Ragchew</b>: czytelny zapis rozmowy i notatki z QSO wypełnione za Ciebie</td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-rtty-light.png" alt="Tryb RTTY w jasnym motywie: tony mark i space na wodospadzie oraz zdekodowany tekst"></td>
    <td width="50%"><img src="assets/screenshots/web-contest-light.png" alt="Wersja w przeglądarce w obszarze Contest, jasny motyw"></td>
  </tr>
  <tr>
    <td align="center"><b>RTTY</b>: to samo okno dla sygnałów dalekopisowych</td>
    <td align="center"><b>Wersja w przeglądarce</b>: ten sam interfejs w karcie przeglądarki</td>
  </tr>
</table>

Wszystkie zrzuty ekranu pokazują sygnały symulowane i zmyślone znaki wywoławcze.

**Wolisz ciemny ekran?** Każdy obszar jest też w ciemnym motywie (Ustawienia, Wygląd):

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-contest-dark.png" alt="Obszar Contest w ciemnym motywie"></td>
    <td width="50%"><img src="assets/screenshots/app-dx-dark.png" alt="Obszar DX w ciemnym motywie"></td>
  </tr>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-rtty-dark.png" alt="Tryb RTTY w ciemnym motywie"></td>
    <td width="50%"><img src="assets/screenshots/web-contest-dark.png" alt="Wersja w przeglądarce w ciemnym motywie"></td>
  </tr>
</table>

## Wypróbuj w przeglądarce

Wersja w przeglądarce to ten sam dekoder (Rust skompilowany do WebAssembly) z takim
samym interfejsem jak program na komputer. Nic się nie instaluje i nic nie jest wysyłane:
dźwięk zostaje w Twojej przeglądarce. Po pierwszej wizycie działa też bez internetu.

<p align="center"><img src="assets/screenshots/web-ragchew-light.png" alt="Wersja w przeglądarce w obszarze Ragchew, jasny motyw" width="760"></p>

**[Otwórz Modern CW Decoder w przeglądarce](https://sp9eps.github.io/modern-cw-decoder/)**

Użyj Chrome lub Edge na komputerze. Podaj dźwięk z wejścia mikrofonowego (audio z
radia) albo otwórz plik WAV. Wysyłanie tekstu do N1MM z przeglądarki korzysta z Web
Serial, który mają tylko Chrome i Edge.

Strona ma też układ na telefon (okno do 600 px szerokości): większe cele dotykowe (co
najmniej 44 na 44 px), ustawienia pod przyciskiem ⚙ i pasek stanu zawijany do drugiego
wiersza. Program na komputer nie ma układu telefonu, bo jego okno nigdy nie jest tak wąskie.

<p align="center"><img src="assets/screenshots/web-phone-light.png" alt="Wersja w przeglądarce na telefonie (390 na 844 px): duże przyciski, obszary, waterfall i zdekodowany tekst" width="300"></p>

## Program na Windows

Program na komputer (`cw-app.exe`) to natywna aplikacja dla 64-bitowego Windows.
Słucha dowolnego wejścia karty dźwiękowej (audio z radia, kodek USB albo wirtualny kabel
audio) i potrafi też dekodować pliki WAV: przeciągnij plik na okno.

**[Pobierz dla Windows](https://github.com/SP9EPS/modern-cw-decoder/releases/latest)**: rozpakuj archiwum i uruchom `cw-app.exe`. W
archiwum jest program, narzędzie wiersza poleceń `cw-cli.exe`, model i pliki z danymi.
Możesz też [zbudować go samodzielnie](guide/building.md).

### Szybki start

1. [Pobierz](https://github.com/SP9EPS/modern-cw-decoder/releases/latest), rozpakuj i uruchom `cw-app.exe`.
2. Samouczek przy pierwszym uruchomieniu pyta o Twój znak (dla alarmu; możesz pominąć)
   i o wejście audio. Naciśnij **Check level** i trzymaj szczyty poniżej −6 dBFS.
3. Wybierz obszar pracy na górnym pasku: **Ragchew**, **Contest**, **DX** lub **Nauka** (Ctrl+1/2/3/4).
4. Naciśnij **Start** (Ctrl+Shift+Enter). W trybie **One** kliknij sygnał na wodospadzie,
   aby się na niego nastroić.
5. Czytaj zapis. Kliknij znak, aby go skopiować.

Wskazówki dla radia: filtr CW około 500 Hz do 2,4 kHz, szybki AGC albo AGC wyłączony i
brak przesterowania. Pasek stanu powie, gdy poziom jest za cichy lub za głośny.

## Tryby i obszary pracy

Dwa niezależne wybory na górnym pasku: **co dekodować** (One / All / RTTY) oraz
**jaki rodzaj pracy prowadzisz** (Ragchew / Contest / DX / Nauka). W skrócie:

| | Co robi | Do czego |
|---|---|---|
| **One** | Dekoduje sygnał na ustawionej częstotliwości. Klikaj wodospad lub używaj strzałek, by się nastroić; automatyczne strojenie (AFC) podąża za niewielkim dryfem. | Codzienna praca, jedno QSO naraz |
| **All** | Znajduje każdy sygnał CW w paśmie i daje mu osobny kanał (domyślnie do 8, maksymalnie 16), z częstotliwością, prędkością i tekstem. | Obserwowanie fragmentu pasma; tryb pomocniczy |
| **RTTY** | Odbiera RTTY (ITA2): 45,45, 50 lub 75 bodów, przesunięcia od 85 do 850 Hz, normalne lub odwrócone. | Zawody RTTY i nasłuch |
| **Ragchew** | Zapis podzielony na nadawania (overs); notatki z QSO (imię, QTH, RST, radio, moc, antena, pogoda, wiek) wyciągnięte z tekstu. | Rozmowy |
| **Contest** | Karta wymiany z CALL, RST i strefą, numerem kolejnym lub innym polem; powtórzenia są głosowane; strefa sprawdzana względem kraju znaku. Radar zawodów i kolejka następnych stacji. Katalog 9 zawodów (CW i RTTY) z uwagami o regulaminie. | Zawody, obok loggera |
| **DX** | Karta DX: stacje, z którymi DX pracował, jego tempo w QSO na godzinę i gdzie słucha (`UP 2`); znak DX jest śledzony tak jak Twój własny. | Wyprawy DX i pile-upy |
| **Nauka** | Dekoder jako klucz odpowiedzi: tekst jest ukryty do ustawionego opóźnienia, z powtórką, pętlą, zwolnieniem i quizem. Wymaga wejścia na żywo. | Nauka czytania CW z pasma |

<p align="center"><img src="assets/screenshots/web-rtty-light.png" alt="RTTY w obszarze Contest wersji w przeglądarce: karta wymiany, znaczniki znaków i wiersz Radaru z fazą QSO" width="860"></p>

Szczegóły, ustawienia i do czego służy każda opcja: [Tryby i obszary pracy](guide/modes.md). Każda funkcja krok po kroku, ze zrzutami: [Podręcznik funkcji](guide/features.pl.md).

**Regulaminy zawodów.** Używanie dekodera CW może zmienić kategorię zgłoszenia, a
dekodowanie wielu sygnałów naraz w niektórych zawodach liczy się jako dekoder
wielokanałowy. Program pokazuje uwagę przy każdych zawodach z katalogu, ale zawsze
sprawdź aktualny regulamin samodzielnie.

## Nauka: ćwicz czytanie CW na żywym paśmie

Czwarty obszar pracy (Ctrl+4; w przeglądarce Alt+4) służy do nauki odbioru CW na prawdziwych
nadaniach. Słuchasz i próbujesz czytać sam; tekst dekodera pokazuje się dopiero po krótkim
opóźnieniu (domyślnie jedno słowo), więc działa jak klucz odpowiedzi. Nic nie wpisujesz i
nie są zbierane żadne statystyki. Potrzebne jest źródło na żywo (wejście karty dźwiękowej);
pliki WAV nie mają odsłuchu. Używaj słuchawek: przy głośnikach mikrofon słyszy dźwięk i sprzęga.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-learn-light.png" alt="Obszar Nauka w programie: opóźnienie odsłaniania, pomoce, rząd powtórek z Farnsworthem i pasek kluczowania"></td>
    <td width="50%"><img src="assets/screenshots/web-learn-light.png" alt="Obszar Nauka wersji w przeglądarce z rzędem powtórek, tempa i Farnsworth"></td>
  </tr>
  <tr>
    <td align="center"><b>Program na komputer</b>: rząd powtórek, tempa i Farnsworth</td>
    <td align="center"><b>Wersja w przeglądarce</b>: ten sam rząd w przeglądarce</td>
  </tr>
</table>

- **Opóźnienie odsłaniania.** Nieodsłonięte litery są kropkami. Opóźnienie ustawiasz w
  słowach albo znakach, możesz też pracować **na ślepo** (nic się nie pokazuje, dopóki nie
  naciśniesz `R`).
- **Powtórka i pętla.** Program trzyma ostatnie 5 minut dźwięku: powtórz ostatnie 5, 10
  lub 20 sekund albo od ostatniego słowa, zatrzymaj, zapętl fragment i wróć na żywo.
  Tekst idzie za dźwiękiem.
- **Zwolnienie** powtórki do 75, 50 lub 35 % **bez zmiany wysokości tonu**; **auto tempo**
  (domyślnie wyłączone) pilnuje, by stacja nie była szybsza, niż czytasz.
- **Własny ton.** Każda stacja gra tym samym, wygodnym tonem (domyślnie 600 Hz) przez wąski
  filtr. Dekoder nadal dostaje oryginalny dźwięk.
- **Farnsworth.** W powtórkach, pętlach i po pauzie wydłużane są tylko przerwy między
  znakami i słowami; same znaki grają w pierwotnym tempie i tonie.
- **Karta „Stacje”.** Pokazuje otwarte kanały z częstotliwością, tempem i siłą oraz światło:
  zielone (w Twoim limicie tempa i dość silny), żółte (graniczna), czerwone (za trudna:
  za szybko albo za słabo, więc klucz odpowiedzi jest niepewny) albo szare (za mało znaków).
  Nie pokazuje tekstu stacji, więc nie podpowiada. Wybierz poziom (początkujący 10, średni
  18, zaawansowany 28 WPM) albo ustaw własne limity.
- **Pomoce pod tekstem**, każda na osobnym przełączniku: pasek z prawdziwymi kropkami i
  kreskami, objaśnienia skrótów, kodów Q i prosignów po najechaniu, skąd nadaje stacja,
  uwaga „to już N. raz” oraz ślad tempa i siły.
- **Quiz** (domyślnie wyłączony): po zakończonej wymianie pyta o znak wywoławczy, cztery
  odpowiedzi (`1` do `4`).

Uczciwe ograniczenia: **klucz odpowiedzi to odczyt dekodera i bywa błędny**, także tam, gdzie
nie ma `?`; przy słabym sygnale i dużej szybkości traktuj go jako wskazówkę. Progi światła
zmierzono na sygnałach syntetycznych, nie na prawdziwym paśmie. Opóźnień odsłuchu na żywo,
brzmienia zwolnienia i zmiany tonu oraz złączeń pętli nie sprawdzono na prawdziwym sprzęcie
ani w Windows. Strona nie odsłuchuje odbiornika SDR przez most (program tak).

## Radar zawodów i następne stacje

W obszarze **Contest** pod kartą wymiany stoi karta **Radar**. Wylicza stacje w odbieranym
wycinku (do 40, od najniższej częstotliwości): częstotliwość, znak (`?` przy niepewnym),
tempo (CW) albo bod i przesunięcie (RTTY), poziom, wiek ostatniego odczytu i **fazę**
ostatniego nadania: CQ, wymiana, prośba o powtórzenie (`AGN`, `?`, `QRZ?`) albo
prawdopodobny koniec (`TU`, `73`, `SK`). Przy każdej fazie jest napisane, czy to fakt (ze
słów), czy przypuszczenie. Gdy dowód jest słaby, Radar mówi „brak rozpoznanej fazy”.
Pokazuje tylko, co usłyszano: nie rozstrzyga, kto komu odpowiedział.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-radar-light.png" alt="Radar zawodów: stacje z częstotliwością, znakiem, tempem, poziomem i fazą, kolejka następnych stacji i prognoza końca QSO"></td>
    <td width="50%"><img src="assets/screenshots/app-radar-light.png" alt="Karta Radar w programie w trybie All"></td>
  </tr>
  <tr>
    <td align="center"><b>Wersja w przeglądarce</b>: Radar z kolejką i prognozą</td>
    <td align="center"><b>Program na komputer</b>: karta Radar w trybie All</td>
  </tr>
</table>

- **Następne stacje.** Na górze karty: do trzech propozycji i jedna przypięta. Klawisze
  (tylko obszar Contest): `N` dalej, `F` przypnij lub odepnij, `K` pomiń do następnego CQ,
  `H` słuchaj (ustawia ton programu na tę stację, **nic nie idzie do radia**), `B` wróć. W
  obszarze DX kolejka jest pod kartą DX, tylko z przyciskami.
- **Smart S&P (punktacja).** W zwiniętym domyślnie wierszu „Ustawienia punktacji” ustawiasz
  własne tempo i strategię: *łatwa łączność*, *szybka łączność* albo *mała konkurencja*.
  Każda stacja dostaje grupę (możliwe okno tuż po CQ, przygotuj się, obserwuj), punkty 0–100 i
  powody. Punkty to Twoja preferencja przy wybranej strategii, **nie szansa na łączność**.
- **Prognoza końca QSO** (eksperyment, domyślnie wyłączona, tylko CW). Dla stacji, która w tej
  sesji powtórzyła ten sam cykl co najmniej trzy razy, pokazuje z grubsza, ile sekund potrwa
  zamknięcie. To przypuszczenie z jej wcześniejszych cykli; przy słabych dowodach brak prognozy.
- **Magiczne zaznaczenie i Lupa** (klawisz `Z`, prawy przycisk albo przeciągnięcie myszą po
  waterfallu). Zaznacz prostokąt czasu i częstotliwości (domyślnie ostatnie 6 s, około
  150 Hz po obu stronach strojenia), odsłuchaj go przefiltrowany, opcjonalnie własnym tonem
  i wolniej, i przeczytaj ponownie. Drugi odczyt stoi obok oryginału z zaznaczonymi różnicami
  i nigdy nie trafia do głównego tekstu. Wymaga wejścia na żywo.
- **RTTY też.** Radar, faza nadania i znaczki znaków (√ i ≈ z listy Super Check Partial)
  działają w RTTY, a dla **CQ WW RTTY** karta wymiany czyta po strefie drugie pole (stan lub
  prowincję).

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-magnify-light.png" alt="Magiczne zaznaczenie w wersji w przeglądarce: prostokąt na waterfallu i odczyt oryginalny obok drugiego"></td>
    <td width="50%"><img src="assets/screenshots/app-magnify-light.png" alt="Magiczne zaznaczenie w programie: panel Lupy z oboma odczytami"></td>
  </tr>
  <tr>
    <td align="center"><b>Wersja w przeglądarce</b>: panel Lupy</td>
    <td align="center"><b>Program na komputer</b>: panel Lupy</td>
  </tr>
</table>

Uczciwe ograniczenia: **wszystkie pomiary Radaru i kolejki wykonano na sygnałach
syntetycznych; na nagraniach z prawdziwego pasma nic nie mierzono.** Kolejka i Radar bywają
spóźnione albo pomijają stację, więc nie zastępują słuchu. Prognoza spełniła progi tylko na
dwóch ziarnach oceny i jest wrażliwa na ziarno, dlatego jest domyślnie wyłączona. Drugi odczyt
Magicznego zaznaczenia jest na surowym wycinku, bez filtra. Odczyt dekodera bywa błędny także
bez `?`. Pracy z N1MM w trakcie prawdziwych zawodów nie sprawdzono.

## Widoki waterfalla

Waterfall może iść w obu kierunkach, a jego wygląd to sprawa gustu, nie dekodowania:
obraz służy tylko do oglądania i nigdy nie zmienia tego, co jest dekodowane.

- **Pionowy albo poziomy.** Pionowy to klasyczny waterfall: częstotliwość w poprzek,
  czas płynie w dół. Poziomy obraca go o 90 stopni: czas płynie od prawej do lewej jak
  na taśmie wykresu, częstotliwość jest na osi pionowej, a przy tonie każdego sygnału
  stoi etykieta ze znakiem (w trybie **All** razem z kartą na każdy kanał). Wybierasz go
  w ustawieniu **Waterfall direction** (Kierunek waterfalla).
- **Dziesięć wyglądów** pod przyciskiem **Waterfall** (pod obrazem, z prawej): **Klasyk**
  (domyślny), **Lód**, **Żar**, **Neon**, **Bursztyn CRT**, **Zielony fosfor**,
  **Viridis**, **Zorza**, **Papier** (jasne tło, ciemny tusz) i **Grzbiety** (linia
  profilu na każdy wiersz zamiast pikseli).
- **Gotowe zestawy** (**Spokojna**, **Żywa**, **Retro CRT**) ustawiają animację jednym
  kliknięciem: płynne albo skokowe przewijanie, wygasanie starych wierszy, poświatę i
  błysk na krawędzi, gdy stacja kluczuje. Szybkość obrazu ustawia się osobno dla każdego
  kierunku.
- **Auto scale (Auto).** Przy włączonym **Auto** (domyślnie) obraz sam dobiera zakres:
  szum zostaje ciemny, sygnały się wyróżniają i nie zlewają się w biel, niezależnie od
  wzmocnienia odbiornika. **Kontrast** i **jasność** nadal możesz ustawić po swojemu.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-wf-vertical.png" alt="Pionowy waterfall: częstotliwość w poprzek, czas w dół"></td>
    <td width="50%"><img src="assets/screenshots/web-wf-horizontal.png" alt="Poziomy waterfall: czas od prawej do lewej, częstotliwość na osi pionowej, etykieta przy tonie"></td>
  </tr>
  <tr>
    <td align="center"><b>Pionowy</b>: częstotliwość w poprzek, czas w dół</td>
    <td align="center"><b>Poziomy</b>: czas od prawej do lewej, etykiety przy tonach</td>
  </tr>
</table>

<table>
  <tr>
    <td width="33%"><img src="assets/screenshots/web-look-ice.png" alt="Wygląd waterfalla Lód"></td>
    <td width="33%"><img src="assets/screenshots/web-look-magma.png" alt="Wygląd waterfalla Żar"></td>
    <td width="33%"><img src="assets/screenshots/web-look-amber.png" alt="Wygląd waterfalla Bursztyn CRT"></td>
  </tr>
  <tr>
    <td align="center"><b>Lód</b></td>
    <td align="center"><b>Żar</b></td>
    <td align="center"><b>Bursztyn CRT</b></td>
  </tr>
  <tr>
    <td width="33%"><img src="assets/screenshots/web-look-viridis.png" alt="Wygląd waterfalla Viridis"></td>
    <td width="33%"><img src="assets/screenshots/web-look-paper.png" alt="Wygląd waterfalla Papier"></td>
    <td width="33%"><img src="assets/screenshots/web-look-ridges.png" alt="Wygląd waterfalla Grzbiety"></td>
  </tr>
  <tr>
    <td align="center"><b>Viridis</b></td>
    <td align="center"><b>Papier</b></td>
    <td align="center"><b>Grzbiety</b></td>
  </tr>
</table>

Program na komputer ma te same widoki i ustawienia; tu poziomy waterfall w obszarze
Contest:

<p align="center"><img src="assets/screenshots/app-wf-horizontal.png" alt="Program na komputer z poziomym waterfallem w obszarze Contest, tryb All z kartą na każdy kanał" width="860"></p>

## Tryb paska

Naciśnij **Bar** (Ctrl+.), by zwęzić program do wąskiego paska z najnowszymi
zdekodowanymi słowami, prędkością i poziomem sygnału. Ustaw go tuż nad albo pod oknem
wpisów loggera i pracuj dalej; ten sam skrót (Ctrl+.) albo przycisk na pasku (**Window** w programie na komputer) przywraca pełne okno.

- **Program na komputer:** pasek jest zawsze na wierzchu innych okien. Pełne okno też
  można trzymać na wierzchu przyciskiem **On top** (Ctrl+T).
- **Wersja w przeglądarce:** w Chrome i Edge pasek otwiera się jako osobne małe okno,
  które zostaje na wierzchu innych okien; w przeglądarkach bez tej funkcji strona składa
  się w pasek w miejscu.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/app-bar.png" alt="Program na komputer jako wąski pasek zawsze na wierzchu"></td>
    <td width="50%"><img src="assets/screenshots/web-bar.png" alt="Wersja w przeglądarce jako pasek"></td>
  </tr>
  <tr>
    <td align="center"><b>Program na komputer</b>: zawsze na wierzchu</td>
    <td align="center"><b>Wersja w przeglądarce</b>: ten sam pasek</td>
  </tr>
</table>

## Przyjazny dla loggera

Dekodowanie to tylko połowa pracy: znak i tak musi trafić do dziennika. Dlatego znaki
łatwo jest złapać.

- **Kliknij znak, aby go skopiować.** Kliknięcie znaku w tekście, na liście **Znaki
  wywoławcze** albo na karcie wkłada go do schowka, a pasek stanu mówi `copied DL1ABC`
  (po polsku `skopiowano DL1ABC`). Potem wklejasz go w polu znaku w loggerze.
- **Ctrl+Shift+C** kopiuje najnowszy znak bez myszy. W obszarze Contest bierze najpierw
  stację z karty wymiany. Własny znak operatora nigdy nie jest kopiowany.
- **Karta wymiany** trzyma osobno stację prowadzącą run i wywołującą, z CALL, RST i strefą
  albo numerem kolejnym dużą czcionką; kliknięcie pola kopiuje je. Strefa niepasująca do
  kraju znaku jest oznaczana.

<table>
  <tr>
    <td width="65%"><img src="assets/screenshots/web-click-copies.png" alt="Kliknięcie znaku DL1ABC na liście Znaki wywoławcze: pasek stanu pokazuje copied DL1ABC"></td>
    <td width="35%"><img src="assets/screenshots/web-card-exchange.png" alt="Karta wymiany: stacja prowadząca run i wywołująca, z CALL, RST i strefą"></td>
  </tr>
  <tr>
    <td align="center"><b>Jedno kliknięcie</b> i znak jest w schowku</td>
    <td align="center"><b>Karta wymiany</b>: gotowa do wpisania</td>
  </tr>
</table>

## 16 języków

Cały interfejs, razem z samouczkiem i podpowiedziami, jest w 16 językach: angielskim,
polskim, niemieckim, francuskim, hiszpańskim, włoskim, portugalskim (Portugalia i
Brazylia), niderlandzkim, szwedzkim, czeskim, ukraińskim, rosyjskim, chińskim, japońskim
i koreańskim. Wybierasz go w Ustawieniach, na karcie **Appearance** (Wygląd); program na
komputer przy pierwszym starcie sam wybiera język systemu. Obie wersje mają te same
teksty.

<table>
  <tr>
    <td width="50%"><img src="assets/screenshots/web-settings-light.png" alt="Okno Ustawienia wersji w przeglądarce, karta Context: katalog zawodów z uwagą o regulaminie"></td>
    <td width="50%"><img src="assets/screenshots/app-settings-light.png" alt="Okno Ustawienia programu, karta Context"></td>
  </tr>
  <tr>
    <td align="center"><b>Wersja w przeglądarce</b></td>
    <td align="center"><b>Program na komputer</b></td>
  </tr>
</table>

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

## Integracja z N1MM Logger+

Modern CW Decoder może zapisywać zdekodowany tekst na port szeregowy, który N1MM Logger+
czyta jak TNC, dzięki czemu tekst pojawia się w oknie **CW Reader** w N1MM. Potrzebna
jest para wirtualnych portów szeregowych (na przykład com0com): jeden koniec dla
dekodera, drugi dla N1MM.

- Program na komputer: Ustawienia, karta **N1MM**, port TNC (np. `COM16`), **Connect**.
- Wersja w przeglądarce: Ustawienia, karta **N1MM**, **Connect TNC port** (Chrome lub
  Edge, Web Serial).
- Działa w trybie **One** (jeden strumień tekstu na port).
- Dekoder tylko zapisuje tekst. Nie kluczuje radia, niczego nie czyta z N1MM i nie
  wysyła spotów.

Krok po kroku: [N1MM Logger+](guide/n1mm.md).

## Jak to zbudowano

Dekoder jest napisany w Ruście: cyfrowe przetwarzanie sygnałów, środowisko uruchomieniowe
sieci neuronowej (ONNX przez `tract`, więc bez Pythona i bez GPU), model językowy i
logika znaków dla kontekstu oraz interfejs na komputer. Ten sam rdzeń działa w programie
dla Windows i, skompilowany do WebAssembly, w przeglądarce, gdzie sama strona to zwykły
JavaScript.

Model Machine Learning uczy się na **symulatorze CW**, który produkuje miliony zróżnicowanych
klipów: nadawanie maszynowe i ręczne (klucz prosty, bug, paddle), 8 do 50 WPM, szum,
fading, trzaski atmosferyczne, sąsiednie stacje oraz filtr i AGC odbiornika. Każdy klip
ma doskonały zapis tekstu, więc model uczy się z prawdy, nigdy z własnych domysłów.

Dowodem jest prawdziwe pasmo. Autor nagrał weekend zawodów CW na kilku pasmach
szerokopasmowym odbiornikiem SDR, a kandydaci na model są oceniani na tych nagraniach
automatycznie, względem spotów Reverse Beacon Network: dziesiątki tysięcy spotowanych
transmisji samej niedzieli zawodów. Obecny model, `cw-v1-s-v6`, stał się domyślny, bo
skopiował więcej spotowanych znaków niż model przed nim.

Każda zmiana kodu musi też przejść zamrożone zestawy testowe i bramki jakości, zanim
zostanie przyjęta.

Jak każdy dekoder, najlepiej czyta wyraźne sygnały: sprawdzaj znaki i wymiany, na których
Ci zależy.

## FAQ

<details>
<summary><b>Czy nadaje albo kluczuje moje radio?</b></summary>

Nie. Tylko odbiera. Port szeregowy służy wyłącznie do zapisu zdekodowanego tekstu dla N1MM.
</details>

<details>
<summary><b>Jakie radia działają?</b></summary>

Każde, którego audio dociera do komputera: wejście karty dźwiękowej, wbudowany kodek
audio USB albo wirtualny kabel audio. Odbiór SDR wprost (przez SoapySDR) jest
**eksperymentalny**: działa na atrapie odbiornika i na plikach, ale nie był jeszcze
wypróbowany na prawdziwym urządzeniu, więc na nim nie polegaj. Opis (po angielsku): [SDR](guide/sdr.md).
</details>

<details>
<summary><b>Czy wysyła spoty do klastra?</b></summary>

Nie. To asystent dla jednego operatora przy radiu. Tryb **All** dekoduje każdy sygnał w
Twoim paśmie audio, ale nie łączy się z siecią klastrów. Jest opcjonalny lokalny serwer
telnet na Twoim komputerze dla loggera (domyślnie wyłączony); spoty z własnego dekodera
mogą wpłynąć na Twoją kategorię w zawodach (Assisted).
</details>

<details>
<summary><b>Czy potrzebuję GPU albo szybkiego komputera?</b></summary>

Nie. Zwykły 4-rdzeniowy komputer uruchamia go z dużym zapasem.
</details>

<details>
<summary><b>Czy uczy się z moich nagrań?</b></summary>

Nie, nic nie uczy się automatycznie i nic nie opuszcza Twojego komputera. Możesz
dobrowolnie dołączyć nagranie do zgłoszenia problemu (patrz niżej).
</details>

<details>
<summary><b>Czy mogę go użyć w zawodach?</b></summary>

To zależy od regulaminu zawodów. W wielu zawodach dekoder CW oznacza kategorię Assisted,
a dekodowanie wielu sygnałów naraz może być zabronione poza kategorią Unlimited. Program
pokazuje uwagę przy każdych zawodach z katalogu, ale liczy się aktualny regulamin.
</details>

<details>
<summary><b>Gdzie są moje pliki?</b></summary>

Opcjonalne dzienniki sesji i dźwięk trafiają do `Documents\ModernCwDecoder\sessions`.
Zawierają znaki innych stacji, więc nie publikuj ich bez zgody.
</details>

Więcej: [FAQ](guide/faq.md).

## Zgłoś problem

Złe dekodowanie to najbardziej przydatne zgłoszenie, jakie możesz wysłać. Proszę
[otwórz zgłoszenie (issue)](https://github.com/SP9EPS/modern-cw-decoder/issues) i dołącz:

- **krótkie nagranie** (WAV, 10 do 60 sekund) sygnału, który został zdekodowany źle, oraz
  to, co naprawdę nadano, jeśli wiesz. Wskazówka: **Ctrl+B** oznacza ostatnie 15 sekund
  jako zdekodowane źle w dzienniku sesji, a przycisk **Record** zapisuje dźwięk z wejścia;
- **wersję** (Ustawienia, About; albo `cw-cli --version`) i czy to był program na
  komputer, czy wersja w przeglądarce (i jaka przeglądarka);
- swoje **ustawienia**: obszar pracy, One / All / RTTY, dekoder, kontekst włączony lub nie;
- radio, ustawienia filtra i AGC oraz pasmo i rodzaj emisji, na którym pracowałeś.

Nagrania innych stacji to ich transmisje: udostępniaj tylko krótkie fragmenty i tylko to,
co chcesz udostępnić.

## Współtworzenie

Pomysły, zgłoszenia błędów i pull requesty są mile widziane. Przed większą zmianą otwórz
zgłoszenie (issue), żebyśmy mogli porozmawiać. Kontrole do uruchomienia przed pull
requestem są wymienione w [Building](guide/building.md#checks).
Zob. też [CONTRIBUTING.pl.md](CONTRIBUTING.pl.md), w tym jak poprawić tłumaczenie.

## Podziękowania

- **Super Check Partial** ([supercheckpartial.com](https://supercheckpartial.com)): baza
  znaków (`MASTER.SCP`) używana do kontekstu i sprawdzania znaków. Jest pobierana przy
  budowaniu programu i nie należy do tego repozytorium.
- **Reverse Beacon Network** ([reversebeacon.net](https://www.reversebeacon.net)): dane
  RBN posłużyły przy tworzeniu dekodera, do oceny i strojenia go na prawdziwych
  nagraniach z pasma.
- Pliki krajów **cty.dat** autorstwa AD1C (licencja w `databases/cty-LICENSE.txt`).
- Lista angielskich słów **SCOWL** (poziomy do 60; Kevin Atkinson i źródła wymienione w licencji; zmieniona, zob. nagłówek) do premii za słowa w „Poprawiaj na bieżąco” (licencja w `databases/scowl-LICENSE.txt`, dołączana obok listy).
- Zbudowany z użyciem [Rust](https://www.rust-lang.org), [tract](https://github.com/sonos/tract),
  [egui/eframe](https://github.com/emilk/egui) i [cpal](https://github.com/RustAudio/cpal),
  oraz wielu innych bibliotek open source.

Autor: **SP9EPS** ([QRZ.com](https://www.qrz.com/db/SP9EPS)).

## Licencja

Kod i model: [Apache License 2.0](LICENSE). Model jest dystrybuowany jako
`models/v7/modern-cw-model-v7.zip` na tej samej licencji. `MASTER.SCP` i `cty.dat`
mają własne warunki.

<div align="center">

**73 i dobrej kopii!**

</div>
