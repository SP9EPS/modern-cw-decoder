# Podręcznik funkcji

[Wróć do README](../README.pl.md) · [English](features.md) · **Polski**

Wszystko, co potrafi Modern CW Decoder, z punktu widzenia operatora przy radiu: co daje każda
funkcja, jak jej użyć i gdzie są jej granice. Program na Windows i wersja w przeglądarce mają
ten sam układ, te same przyciski i te same skróty; gdy któraś się różni, tekst o tym mówi.
Nazwy przycisków podajemy tak, jak widać je w polskim interfejsie. Pozostałe przewodniki
(tryby, N1MM, FAQ) są po angielsku.

> **Najważniejsza nowość: Nauka uczy na żywym paśmie, nie na symulacji.** Większość trenażerów
> CW gra wygenerowany tekst. Tu ćwiczysz na stacjach, które nadają w tej chwili, z prawdziwym
> szumem, QSB i prawdziwymi „fistami”, a dekoder jest Twoim kluczem odpowiedzi. Szczegóły w
> rozdziale [Nauka](#nauka-ćwicz-czytanie-cw-na-żywym-paśmie).
>
> **Cel projektu to human level performance**, czyli czytanie CW na poziomie wprawnego
> operatora. To cel, a nie wynik, którym możemy się dziś pochwalić. Co zmierzono, a czego
> jeszcze nie, jest w README, rozdział [Jak dobrze działa](../README.pl.md#jak-dobrze-działa).

Wszystkie zrzuty ekranu pokazują sygnały symulowane i zmyślone znaki wywoławcze. Na zrzutach
jest angielski interfejs albo ten, który wskazuje podpis.

## Spis treści

| | |
|---|---|
| **Słuchanie i dekodowanie** | [Jeden, Wiele i RTTY](#jeden-wiele-i-rtty) · [Strojenie i AFC](#strojenie-i-afc) · [Waterfall](#waterfall-widoki-i-wyglądy) |
| **Zrozumieć tekst** | [Kontekst i podpowiedzi znaków](#kontekst-podpowiedzi-znaków-i-alternatywne-odczyty) · [Alarmy](#alarm-własnego-znaku-i-obserwowane-znaki) · [Transkrypt](#transkrypt) |
| **Obszary pracy** | [Ragchew, Contest, DX](#obszary-pracy-ragchew-contest-i-dx) · [Nauka](#nauka-ćwicz-czytanie-cw-na-żywym-paśmie) |
| **Zawody** | [Radar, Smart S&P, kolejka](#radar-zawodów-smart-sp-i-kolejka-następnych-stacji) · [Magiczne zaznaczenie](#magiczne-zaznaczenie-i-lupa) · [Zawody RTTY](#zawody-rtty) |
| **Pliki i logowanie** | [Pliki i nagrywanie](#pliki-i-nagrywanie) · [N1MM i TNC](#n1mm-logger-i-port-tnc) · [Spoty i radio](#spoty-dla-loggera-i-synchronizacja-z-radiem) · [SDR](#sdr-eksperyment) |
| **Wygoda** | [Ustawienia](#ustawienia) · [Języki](#16-języków) · [Motywy i spokojny wygląd](#motywy-wygląd-i-spokojny-projekt) · [Tryb paska](#tryb-paska) · [Telefon](#układ-na-telefon) · [Skróty](#skróty-klawiszowe) · [Prywatność](#prywatność) |

---

## Jeden, Wiele i RTTY

Na górnym pasku są dwa niezależne wybory. Pierwszy: **co dekodować**: **Jeden** sygnał,
**Wiele** sygnałów albo **RTTY**. Drugi: **jaką pracę prowadzisz**, czyli obszar pracy
(zobacz [niżej](#obszary-pracy-ragchew-contest-i-dx)). Zmieniasz je w każdej chwili, a
tekst, który już masz, zostaje.

| Tryb | Co daje |
|---|---|
| **Jeden** | Dekoduje sygnał na ustawionej częstotliwości, w najlepszej jakości. Codzienna praca, jedno QSO naraz. Jedyny tryb, który wysyła tekst do N1MM. |
| **Wiele** | Znajduje każdy sygnał CW w paśmie audio i daje mu osobny kanał z częstotliwością, tempem i tekstem: domyślnie 8 kanałów, od 1 do 16 w Ustawieniach, karta Dekoder. Dobry do podglądu fragmentu pasma. |
| **RTTY** | Odbiera RTTY (ITA2): 45,45, 50 lub 75 bodów, odstępy 85, 170, 200, 425 lub 850 Hz, normalnie lub odwrotnie, USOS włączony lub nie. |

<p align="center"><img src="../assets/screenshots/web-ragchew-light.png" alt="Wersja w przeglądarce w obszarze Ragchew: waterfall, zdekodowany tekst i karta boczna" width="760"></p>

**Jak użyć**

1. Naciśnij **Start** (Ctrl+Shift+Enter). Sprawdź, czy szczyty miernika poziomu są poniżej −6 dBFS.
2. Wybierz **Jeden**, **Wiele** lub **RTTY** na górnym pasku (Ctrl+M przełącza Jeden/Wiele, Ctrl+Y przełącza CW/RTTY).
3. W trybie **Jeden** kliknij sygnał na waterfallu, by się na niego nastroić. W trybie **Wiele**
   kliknij kanał, by słuchać tylko tego sygnału.
4. W **RTTY** kliknij waterfall, by ustawić ton mark; odstęp, szybkość i polaryzację ustawisz w
   Ustawieniach, karta **Dekoder**.

Dekoder to model uczenia maszynowego (Machine Learning), a nie zestaw reguł czasowych: nauczył się CW
z milionów różnorodnych przykładów (nadawanie ręczne, QSB, trzaski, sąsiednie stacje) i nie
wymaga ustawiania tempa. Jest przygotowany na 8 do 50 WPM. Dekoder RTTY to klasyczny demodulator.

**Warto wiedzieć.** **Wiele** to tryb pomocniczy: na zatłoczonym paśmie mogą pojawić się
zdublowane lub śmieciowe kanały, a w wielu zawodach dekodowanie kilku sygnałów naraz oznacza
dekoder wielokanałowy (zobacz [Regulamin zawodów](#regulamin-zawodów)). Tekst bywa błędny także
tam, gdzie nie ma `?`.

## Strojenie i AFC

**Co daje.** Stroisz wzrokiem: waterfall pokazuje, gdzie są sygnały, kliknięcie ustawia
dekoder na jednym z nich, a automatyczne dostrajanie (**AFC**) podąża za małym dryfem, więc
uciekająca stacja Ci nie zginie.

<p align="center"><img src="../assets/screenshots/web-wf-vertical.png" alt="Waterfall ze znacznikiem strojenia na sygnale i podpisem z częstotliwością i tempem" width="760"></p>

**Jak użyć**

1. Kliknij sygnał na waterfallu. Znacznik przeskakuje na niego i przyciąga do najbliższego toru
   (w zasięgu około 30 Hz).
2. Dostrój klawiszami **←** i **→** (10 Hz; z Shiftem 50 Hz), kółkiem myszy albo w polu
   **Częstotliwość**. Krok ustawisz w Ustawieniach, karta Dekoder.
3. **AFC** (automatyczne dostrajanie) włączysz i wyłączysz w Ustawieniach, karta Dźwięk; tam też
   ustawisz zakres, w którym może podążać.
4. Prawy przycisk myszy na waterfallu otwiera menu: słuchaj tutaj, kopiuj częstotliwość,
   Magiczne zaznaczenie.

**Warto wiedzieć.** Używalny zakres tonu to 200 do 3500 Hz; kliknięcie poza nim program odrzuca z
podpowiedzią. Model może zgubić pierwszy znak po długiej ciszy.

## Waterfall: widoki i wyglądy

**Co daje.** Waterfall dopasowany do Twoich oczu i Twojego stanowiska. Obraz służy tylko do
wyświetlania: nigdy nie zmienia tego, co jest dekodowane.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-wf-vertical.png" alt="Waterfall pionowy: częstotliwość w poprzek, czas w dół"></td>
    <td width="50%"><img src="../assets/screenshots/web-wf-horizontal.png" alt="Waterfall poziomy: czas z prawej do lewej, częstotliwość na osi pionowej, podpis przy każdym tonie"></td>
  </tr>
  <tr>
    <td align="center"><b>Pionowy</b>: częstotliwość w poprzek, czas w dół</td>
    <td align="center"><b>Poziomy</b>: czas z prawej do lewej, podpis przy tonie</td>
  </tr>
</table>

<table>
  <tr>
    <td width="33%"><img src="../assets/screenshots/web-look-ice.png" alt="Wygląd waterfalla Lód"></td>
    <td width="33%"><img src="../assets/screenshots/web-look-magma.png" alt="Wygląd waterfalla Żar"></td>
    <td width="33%"><img src="../assets/screenshots/web-look-amber.png" alt="Wygląd waterfalla Bursztyn CRT"></td>
  </tr>
  <tr>
    <td align="center"><b>Lód</b></td>
    <td align="center"><b>Żar</b></td>
    <td align="center"><b>Bursztyn CRT</b></td>
  </tr>
</table>

**Jak użyć**

1. Otwórz Ustawienia (Ctrl+,), karta **Wygląd**. Wybierz **Kierunek waterfalla**: pionowy lub poziomy.
2. Wybierz **Wygląd waterfalla**. Jest ich dziesięć: Klasyk (domyślny), Lód, Żar, Neon, Bursztyn CRT,
   Zielony fosfor, Viridis, Zorza, Papier (jasne tło, na dzień) i Grzbiety.
3. Wybierz gotowy zestaw w **Gotowe zestawy**: **Spokojna**, **Żywa** albo **Retro CRT**
   (przewijanie, wygasanie starych wierszy, poświata, błysk na krawędzi, gdy stacja kluczuje).
4. Zostaw **Auto** włączone, a szum zostanie ciemny, a sygnały będą się wyróżniać niezależnie od
   wzmocnienia odbiornika; **Kontrast waterfalla** i **Jasność waterfalla** ustawisz wedle gustu.
5. **Zakres waterfalla** ogranicza obraz do całego pasma, szerokiego CW albo wąskiego CW.
   Klawisze **+** i **−** zmieniają szybkość przewijania.

**Warto wiedzieć.** Program ma te same widoki i ustawienia. W trybie **Wiele** poziomy waterfall
ma kartę na każdy kanał.

## Kontekst, podpowiedzi znaków i alternatywne odczyty

**Co daje.** Doświadczony operator czyta rytm i kontekst; dekoder też. Po zakończeniu nadania
model językowy i baza znaków Super Check Partial (SCP) mogą poprawić tekst. **Surowy odczyt
nigdy nie jest ukrywany.**

<p align="center"><img src="../assets/screenshots/web-click-copies.png" alt="Kliknięcie znaku DL1ABC na liście Znaki wywoławcze: pasek stanu pokazuje, że skopiowano DL1ABC" width="760"></p>

- **Poprawione znaki** mają pomarańczowe podkreślenie; po najechaniu zobaczysz pierwszy odczyt.
- **Znaczki znaków**: **√** znaczy, że znak jest w bazie SCP, **≈** że pasuje blisko; lista
  ostatnich znaków pokazuje kraj i ile razy znak usłyszano.
- **Niepewne znaki** są szare, nieczytelne zamieniają się w `?`, a drugi wybór dekodera można
  pokazać jako mały podniesiony znak albo w podpowiedzi.
- **Strefy zawodów**: w obszarze Contest karta wymiany oznacza strefę, która nie pasuje do kraju znaku.

<p align="center"><img src="../assets/screenshots/web-corrected-light.png" alt="Znak poprawiony przez kontekst: poprawiony znak jest podkreślony, a pierwszy odczyt pokazuje się po najechaniu myszą" width="760"></p>

**Jak użyć**

1. Ustawienia, karta **Kontekst**: włącz **Kontekst** i wybierz zawody (**Zawody**) oraz format wymiany.
2. W obszarze Ragchew zostaw włączone **Poprawiaj na bieżąco**, by tekst był poprawiany, gdy stacja
   jeszcze nadaje (do około 12 sekund wstecz).
3. W karcie **Wygląd** wybierz, jak oznaczać niepewne znaki, czy alternatywne odczyty pokazywać
   w podpowiedzi czy w tekście i czy przygaszać nadania o niskiej pewności.
4. Kliknij znak w tekście, na liście **Znaki wywoławcze** albo na karcie, by go skopiować;
   Ctrl+Shift+C kopiuje najnowszy.

**Warto wiedzieć.** Kontekst działa z dekoderem neuronowym (model Machine Learning), nie z
klasycznym. W RTTY działają tylko znaczki znaków. Poprawiony tekst to propozycja: sprawdzaj
znaki i wymiany, na których Ci zależy.

## Alarm własnego znaku i obserwowane znaki

**Co daje.** Nie musisz gapić się w ekran. Gdy ktoś woła Twój znak, pojawia się pasek alarmu,
opcjonalnie z dźwiękiem i migającą ikoną na pasku zadań. Są trzy rodzaje: Twój znak, być może
Twój znak (o jeden znak różnicy) i fragment (np. `SP9?`). Ten sam alarm działa dla
dowolnych obserwowanych znaków, na przykład ekspedycji DX.

<p align="center"><img src="../assets/screenshots/app-dx-light.png" alt="Obszar DX w programie: karta DX i pasek alarmu własnego znaku" width="760"></p>

<p align="center"><img src="../assets/screenshots/web-alarm-light.png" alt="Alarm własnego znaku: pasek TWÓJ ZNAK nad waterfallem, znak podświetlony w tekście i alarm w kolejce Radaru" width="760"></p>

**Jak użyć**

1. Kliknij pole znaku na górnym pasku i wpisz swój znak albo użyj Ustawień, karta **Mój znak i alarm**.
2. Tam wybierz rodzaje alarmu, włącz **Dźwięk alarmu** i sprawdź go przyciskiem **Próba**, a inne
   znaki wpisz w **Obserwowane znaki** (np. `3Y0J, ZL7DX`).
3. Gdy pojawi się alarm, naciśnij Esc, by go zamknąć. Dawne alarmy są na liście **Alarmy**;
   kliknięcie jednego przewija transkrypt w to miejsce.

**Warto wiedzieć.** Własne nadawanie nie wywołuje alarmu. Dźwięk może iść na osobne urządzenie
wyjściowe, jeśli je wybierzesz.

## Transkrypt

**Co daje.** Czytelna kopia tego, co odebrano: każde nadanie to osobny akapit z godziną UTC, a
części mają kolory: znaki wywoławcze, słowa proceduralne (`CQ`, `DE`, `K`), raporty i numery.

**Jak użyć**

1. Przewiń w górę w każdej chwili; widok nie skacze, gdy przychodzi tekst, a licznik
   **nowe** (albo klawisz End) przeniesie Cię na dół.
2. Kliknij znak, by go skopiować (pasek stanu pisze `skopiowano DL1ABC`).
3. **Kopiuj wszystko** kopiuje cały tekst; **Pobierz .txt** zapisuje go z godzinami.
4. **Wyczyść** (Ctrl+Backspace) opróżnia transkrypt; **Cofnij** przywraca go w ciągu 10 sekund.
5. Rozmiar tekstu: Ctrl i **+** lub **−**, Ctrl+0 przywraca domyślny (jest też suwak w Ustawieniach).
6. Ctrl+B oznacza ostatnie 15 sekund jako źle zdekodowane; Ctrl+Shift+B pozwala wpisać, co naprawdę
   nadano. To najlepszy materiał do zgłoszenia problemu.

**Warto wiedzieć.** Przygaszenia i znaczniki są tylko na ekranie: kopia i plik zawierają zwykły tekst.

## Obszary pracy: Ragchew, Contest i DX

Każdy obszar ma własne ustawienia (kontekst, rozmiar tekstu, kartę boczną, wysokość waterfalla).
Przełączasz je Ctrl+1, Ctrl+2, Ctrl+3 i Ctrl+4 (w przeglądarce także Alt+1 do Alt+4, bo
przeglądarka może zabierać Ctrl+cyfra dla swoich kart).

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-ragchew-light.png" alt="Obszar Ragchew: transkrypt podzielony na nadania i karta notatek QSO"></td>
    <td width="50%"><img src="../assets/screenshots/app-dx-light.png" alt="Obszar DX: karta DX z częstotliwością nasłuchu, tempem i obsłużonymi stacjami"></td>
  </tr>
  <tr>
    <td align="center"><b>Ragchew</b>: nadania i notatki QSO</td>
    <td align="center"><b>DX</b>: kogo DX łączy i gdzie słucha</td>
  </tr>
  <tr>
    <td colspan="2"><img src="../assets/screenshots/app-contest-light.png" alt="Obszar Contest: zdekodowane wymiany, znaczniki znaków i karta wymiany"></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><b>Contest</b>: karta wymiany, znaczniki znaków i Radar</td>
  </tr>
</table>

| Obszar | Co daje |
|---|---|
| **Ragchew** | Transkrypt podzielony na nadania. Karta **Notatki QSO** wyławia imię, QTH, RST, sprzęt, moc, antenę, pogodę i wiek. |
| **Contest** | Karta **Wymiana** z CALL, RST i strefą, numerem kolejnym lub innym polem, dla stacji prowadzącej i wołającego. |
| **DX** | Karta **DX**: stacje, które DX już obsłużył, jego tempo w QSO na godzinę i gdzie słucha (`UP 2`). |

**Jak użyć**

- **Ragchew.** Każde pole notatki poprawisz ręcznie, a Twoja poprawka nigdy nie jest
  nadpisywana. **Kopiuj notatkę** kopiuje kartę, **Nowe QSO** zaczyna kolejne; wcześniejsze QSO
  zostają na liście.
- **Contest.** Wybierz zawody w Ustawieniach, karta **Kontekst** (katalog ma dziewięć: sześć CW i trzy
  RTTY) albo format ręczny. Powtórzone pola są głosowane, więc znak usłyszany kilka razy jest
  bardziej wiarygodny. Kliknij pole, by je skopiować. **Zamień** (klawisz X) zamienia stację
  prowadzącą i wołającego, gdy program pomylił role.
- **DX.** Wpisz znak DX (program może go podpowiedzieć). Kontekst faworyzuje wtedy ten znak i
  typowe zwroty, a znak jest obserwowany jak Twój własny.

**Warto wiedzieć.** Karta DX śledzi własny sygnał stacji DX; nie dekoduje pile-upu i nie wie, na
jakiej częstotliwości stacja naprawdę słucha. Notatki Ragchew to pomoc: sprawdzaj je.

## Nauka: ćwicz czytanie CW na żywym paśmie

**Co daje.** Tym Modern CW Decoder się wyróżnia. **Nauka działa na prawdziwych stacjach, które
nadają w tej chwili**, a nie na wygenerowanym tekście: prawdziwy szum, prawdziwe QSB, prawdziwe
„fisty”. Słuchasz i próbujesz czytać ze słuchu. Dekoder jest kluczem odpowiedzi: jego tekst
pojawia się dopiero po ustawionym opóźnieniu (domyślnie jedno słowo), więc zawsze wiesz, czy
przeczytałeś dobrze. Niczego nie wpisujesz i nie są zbierane żadne statystyki. Potrzebne jest
wejście na żywo (karta dźwiękowa); pliki nie mają odsłuchu.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-learn-light.png" alt="Obszar Nauka w programie: opóźnienie odsłaniania, pomoce, rząd powtórek z prędkością i Farnsworthem oraz pasek kropek i kresek"></td>
    <td width="50%"><img src="../assets/screenshots/web-learn-light.png" alt="Obszar Nauka w wersji w przeglądarce z rzędem powtórek, prędkości i Farnsworth"></td>
  </tr>
  <tr>
    <td align="center"><b>Program na komputer</b></td>
    <td align="center"><b>Wersja w przeglądarce</b></td>
  </tr>
</table>

<p align="center"><img src="../assets/screenshots/web-stations-light.png" alt="Karta Stacje w obszarze Nauka: światło dla każdej stacji z częstotliwością, szybkością i siłą oraz przyciski poziomu" width="760"></p>

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-hand-light.png" alt="Obszar Nauka z notatką Ręka operatora pod tekstem"></td>
    <td width="50%"><img src="../assets/screenshots/web-quiz-light.png" alt="Quiz w obszarze Nauka: cztery odpowiedzi na znak z właśnie zakończonej wymiany"></td>
  </tr>
</table>

**Jak użyć**

1. Załóż słuchawki (przy głośnikach mikrofon słyszy dźwięk i sprzęga), uruchom wejście na żywo i
   naciśnij Ctrl+4 (w przeglądarce Alt+4).
2. Ustaw **opóźnienie odsłaniania** klawiszami `[` i `]`: o ile Twoje uszy mają wyprzedzać tekst.
   Nieodsłonięte litery są kropkami. Wybierz **Słowa**, **Znaki** albo **Ślepy** (nic się nie
   pokazuje, dopóki nie naciśniesz `R`, **Pokaż wszystko**).
3. Coś umknęło? `,` powtarza ostatnie 5, 10 lub 20 sekund, `W` powtarza od ostatniego słowa, `P`
   robi pauzę, `O` zapętla fragment (koniec: `O`, Esc albo `L`), a `L` (**Na żywo**) wraca do
   dźwięku na żywo. Program trzyma ostatnie 5 minut, a tekst idzie za dźwiękiem.
4. **Prędkość** (`S`): 100, 75, 50 lub 35 procent, **bez zmiany wysokości tonu**. **Auto tempo**
   (domyślnie wyłączone) pilnuje, by stacja nie była szybsza, niż czytasz.
5. **Własny ton**: każda stacja tym samym, wygodnym tonem (domyślnie 600 Hz) przez wąski filtr.
   Dekoder nadal dostaje oryginalny dźwięk.
6. **Farnsworth** (1x, 1,5x, 2x, 3x; domyślnie wyłączony): w powtórkach, pętlach i po pauzie
   wydłużane są tylko przerwy między znakami i słowami; same znaki grają w swoim tempie.
7. Karta **Stacje** pokazuje otwarte kanały z częstotliwością, tempem i siłą oraz światło:
   zielone (w Twoim limicie tempa i dość silna), żółte (graniczna), czerwone (za szybko albo za
   słabo; klucz odpowiedzi jest niepewny), szare (za mało znaków). Nigdy nie pokazuje tekstu
   stacji. Wybierz poziom **Początkujący** (10), **Średni** (18) lub **Zaawansowany** (28 WPM)
   albo ustaw własne limity.
8. Pomoce pod tekstem, każda na osobnym przełączniku: **kropki i kreski**, objaśnienia skrótów,
   kodów Q i prosignów po najechaniu, skąd nadaje stacja, powtórki, ślad tempa i siły oraz uwaga
   **Ręka operatora** (równa albo ręczna, z regularności kropek; nie mówi, jakiego klucza użyto).
9. **Quiz** (domyślnie wyłączony): po zakończonej wymianie pyta o znak wywoławczy, cztery
   odpowiedzi (`1` do `4`).

**Warto wiedzieć.** Klucz odpowiedzi to odczyt dekodera i bywa błędny, także tam, gdzie nie ma
`?`; przy słabym sygnale i dużej szybkości traktuj go jako wskazówkę. Progi świateł zmierzono na
sygnałach syntetycznych, nie na prawdziwym paśmie. Opóźnień odsłuchu na żywo, brzmienia zwolnienia
i złączeń pętli nie sprawdzono na prawdziwym sprzęcie ani w Windows. W wersji w przeglądarce nie da
się odsłuchiwać odbiornika SDR przez most (program to potrafi).

## Radar zawodów, Smart S&P i kolejka następnych stacji

**Co daje.** W obszarze Contest, pod kartą wymiany, **Radar** wylicza stacje w odbieranym
wycinku: częstotliwość, znak (`?`, gdy niepewny), tempo (CW) albo bod i odstęp (RTTY), poziom i
świeżość ostatniego odczytu. Pokazuje też **fazę** ostatniego nadania: CQ, wymiana, prośba o
powtórzenie (`AGN`, `?`, `QRZ?`) albo prawdopodobny koniec (`TU`, `73`, `SK`). **Smart S&P**
ocenia stacje do szukania i wołania, a kolejka **Następne stacje** podpowiada, kogo posłuchać dalej.

<p align="center"><img src="../assets/screenshots/web-radar-light.png" alt="Radar zawodów: stacje z częstotliwością, znakiem, tempem, poziomem i fazą, kolejka następnych stacji i prognoza końca QSO" width="860"></p>

**Jak użyć**

1. Wybierz obszar **Contest** (Ctrl+2). Radar wypełnia się w miarę słyszenia stacji (do 40,
   od najniższej częstotliwości).
2. Spójrz na górę karty: **Następne stacje** pokazują do trzech propozycji i jedną przypiętą.
3. Używaj klawiszy (tylko w obszarze Contest): `N` następna, `F` przypnij lub odepnij, `K` pomiń do
   jej następnego CQ, `H` słuchaj (przestawia ton programu na tę stację; **nic nie idzie do
   radia**), `B` wróć. W obszarze DX kolejka jest na karcie DX, tylko z przyciskami.
4. Otwórz **Ustawienia punktacji** (domyślnie zwinięte), by ustawić własne tempo (10, 18, 28 WPM albo
   swoją wartość) i strategię: **łatwa łączność**, **szybka łączność** lub **mała konkurencja**.
   Każda stacja dostaje grupę (możliwe okno tuż po jej CQ, przygotuj się, obserwuj), punkty od 0
   do 100 i powody.
5. **Prognoza końca QSO** jest domyślnie wyłączona (eksperyment, tylko CW). Po włączeniu, dla stacji,
   która powtórzyła ten sam cykl co najmniej trzy razy, pokazuje z grubsza, ile sekund potrwa
   zamknięcie.

**Warto wiedzieć.** Każda faza jest opisana jako fakt (odczytany ze słów) albo przypuszczenie.
Punkty pokazują Twoją preferencję przy wybranej strategii, **nie szansę na łączność**. **Wszystkie
pomiary Radaru i kolejki wykonano na sygnałach syntetycznych, żadnego na nagraniach z prawdziwego
pasma.** Mogą się spóźnić albo pominąć stację, więc nie zastępują słuchu. Prognoza spełniła progi
tylko na dwóch ziarnach oceny, dlatego jest domyślnie wyłączona.

### Regulamin zawodów

Używanie dekodera CW może zmienić Twoją kategorię zgłoszenia, a dekodowanie wielu sygnałów naraz
w niektórych zawodach liczy się jako dekoder wielokanałowy. Program pokazuje uwagę przy każdych
zawodach z katalogu, z datą sprawdzenia. Aktualny regulamin zawsze przeczytaj sam.

## Magiczne zaznaczenie i Lupa

**Co daje.** Coś utonęło w QRM? Zaznacz to na waterfallu, posłuchaj tylko tego fragmentu,
przefiltrowanego, i niech dekoder odczyta go jeszcze raz.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-magnify-light.png" alt="Magiczne zaznaczenie w wersji w przeglądarce: prostokąt na waterfallu i odczyt oryginalny obok drugiego"></td>
    <td width="50%"><img src="../assets/screenshots/app-magnify-light.png" alt="Magiczne zaznaczenie w programie: panel Lupy z oboma odczytami"></td>
  </tr>
  <tr>
    <td align="center"><b>Wersja w przeglądarce</b></td>
    <td align="center"><b>Program na komputer</b></td>
  </tr>
</table>

**Jak użyć**

1. Naciśnij `Z`, kliknij prawym przyciskiem albo przeciągnij po waterfallu. Pojawi się prostokąt:
   domyślnie ostatnie 6 sekund i około 150 Hz po obu stronach strojenia.
2. Przesuwaj go strzałkami, zmieniaj rozmiar Shiftem ze strzałkami.
3. Enter odczytuje ponownie, Spacja odsłuchuje, `S` zmienia prędkość, Esc zamyka.
4. Drugi odczyt pojawia się obok oryginału z zaznaczonymi różniącymi się słowami.

**Warto wiedzieć.** Wymaga wejścia na żywo (program trzyma ostatnie 5 minut). Drugi odczyt jest
robiony na surowym wycinku, bez filtra, i nigdy nie trafia do głównego tekstu, kart ani Radaru.

## Zawody RTTY

**Co daje.** RTTY ma te same pomoce co CW, gdzie mają zastosowanie: znaczniki znaków ze znaczkami
SCP (**√** i **≈**), kartę wymiany, alarm własnego znaku i Radar z fazą każdego nadania. Dla
**CQ WW RTTY** karta wymiany ma czwartą kolumnę z drugim polem (stan lub prowincja), czytanym po
strefie w obu kolejnościach.

<p align="center"><img src="../assets/screenshots/web-rtty-light.png" alt="RTTY w obszarze Contest wersji w przeglądarce: karta wymiany, znaczniki znaków i wiersz Radaru z fazą QSO" width="860"></p>

**Jak użyć**

1. Naciśnij Ctrl+Y albo przycisk **RTTY** na górnym pasku. Waterfall pokazuje ton mark i space.
2. Kliknij waterfall, by ustawić ton mark. Odstęp, szybkość i polaryzację (odwrócone mark i
   space) ustawisz w Ustawieniach, karta **Dekoder**.
3. W Ustawieniach, karta **Kontekst**, wybierz zawody RTTY: ARRL RTTY Roundup, CQ World Wide DX
   (RTTY) albo CQ WW WPX (RTTY). Lista pokazuje zawody trybu, który odbierasz.

**Warto wiedzieć.** Dekoder RTTY to klasyczny demodulator, nie sieć neuronowa, a RTTY nie ma kontekstu
modelu językowego, tylko znaczki znaków. Pasek stanu pokazuje tempo, odstęp, polaryzację (`NOR` lub
`REV`) i ton mark.

## Pliki i nagrywanie

**Co daje.** Zdekodujesz nagranie tak, jakby szło na żywo, zajrzysz do szerokopasmowego pliku IQ i
nagrasz własny materiał.

<p align="center"><img src="../assets/screenshots/web-iq-light.png" alt="Nagranie IQ w wersji w przeglądarce: szeroki waterfall w kiloherzach RF, prostokąt wybrany Shift i przeciągnięciem oraz przycisk Dekoduj zaznaczenie" width="860"></p>

**Jak użyć**

1. **Otwórz WAV…** (albo przeciągnij plik na okno) odtwarza plik WAV w czasie rzeczywistym tą samą
   drogą co wejście na żywo, z paskiem postępu. Plik nie opuszcza Twojego komputera.
2. Nagranie IQ (szerokopasmowe, z SDR) otwiera się w osobnym panelu z danymi pliku (częstotliwość
   środkowa, szybkość próbkowania, czas początku) i szerokim waterfallem w kilohercach RF. Przybliżasz
   `+` i `−` (czas) oraz `[` i `]` (pasmo), `0` pokazuje cały plik, Spacja odtwarza lub wstrzymuje.
   Przytrzymaj Shift i przeciągnij, by zaznaczyć czas i pasmo, potem **Dekoduj zaznaczenie**;
   kliknięcie toru pozwala go odsłuchać.
3. **Nagraj** zapisuje dźwięk z wejścia do pliku WAV na żądanie (program: w `Dokumenty\ModernCwDecoder`;
   wersja w przeglądarce: plik pobiera się po zatrzymaniu).
4. W Ustawieniach, karta **Sesja**, włącz dziennik sesji (tekst, godziny UTC, znaczniki, alarmy) i,
   jeśli chcesz, archiwum dźwięku sesji. Stare dni mogą być usuwane automatycznie. Strona sama
   niczego nie zapisuje na dysku: dziennik pobierasz ręcznie.
5. Do zgłoszenia problemu: Ctrl+B oznacza ostatnie 15 sekund, **Nagraj** zachowuje dźwięk.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-record-light.png" alt="Górny pasek podczas nagrywania: czerwony przycisk Zapisz WAV z czasem nagrania"></td>
    <td width="50%"><img src="../assets/screenshots/web-settings-session-light.png" alt="Ustawienia, karta Sesja: dziennik sesji i archiwum dźwięku"></td>
  </tr>
</table>

**Warto wiedzieć.** Pliki sesji zawierają znaki innych stacji: nie publikuj ich bez zgody. Strona
czyta tylko początek plików większych niż 256 MiB. Program wiersza poleceń `cw-cli` (w archiwum dla
Windows) też dekoduje pliki i nagrywa dźwięk.

## N1MM Logger+ i port TNC

**Co daje.** Zdekodowany tekst pojawia się w oknie **CW Reader** programu N1MM Logger+. To
najprostszy sposób, jaki oferuje N1MM: silnik **TNC** czytający port szeregowy, a dekoder pisze
na drugi koniec pary portów wirtualnych (na przykład com0com).

**Jak użyć**

1. Utwórz parę portów wirtualnych, na przykład `COM15` i `COM16`. W N1MM ustaw CW Reader na silnik
   **TNC** na `COM15` (9600 bodów, 8N1, bez sterowania przepływem, pusty ciąg inicjalizacji).
2. W dekoderze, Ustawienia, karta **N1MM**: w programie wpisz lub wybierz `COM16` i naciśnij
   **Połącz**; w wersji w przeglądarce (Chrome lub Edge) naciśnij **Połącz z portem TNC** i wybierz port.
3. **Wyślij test** sprawdzi drogę; wybierz **Jeden** i naciśnij **Start**.

Pełne kroki i rozwiązywanie problemów (po angielsku): [N1MM Logger+](n1mm.md).

<p align="center"><img src="../assets/screenshots/web-settings-n1mm-light.png" alt="Ustawienia, karta N1MM: połączenie z portem TNC i linia próbna" width="760"></p>

**Warto wiedzieć.** Dekoder tylko zapisuje tekst (surowe wyjście dekodera, jedna linia na nadanie).
Niczego nie czyta z N1MM i nie kluczuje radia. Potwierdzono, że N1MM pokazuje tak wysłany tekst;
długiej sesji na żywo razem z N1MM jeszcze nie zrobiono.

## Spoty dla loggera i synchronizacja z radiem

**Co daje.** Dwie pomoce na stanowisko, obie domyślnie wyłączone i obie lokalne dla Twojego
komputera. **Synchronizacja z radiem** czyta częstotliwość radia (przez `rigctld` lub `flrig`),
więc oś waterfalla pokazuje prawdziwe kiloherce, a program wie, kiedy nadajesz. **Spoty** podają
Twojemu loggerowi znaki odczytane przez dekoder przez mały lokalny serwer telnet, jak klaster DX.

**Jak użyć**

1. Ustawienia, karta **Radio**: wybierz **Źródło częstotliwości radia**: wyłączone, wpisana ręcznie
   albo `rigctld` / most do radia. Opcjonalnie włącz **Kliknięcie może stroić radio**; wtedy
   menu prawego przycisku na waterfallu potrafi nastroić Twoje radio.
2. Dla spotów, w tej samej karcie włącz **Podawaj spoty loggerowi na tym komputerze** i wpisz swój
   znak. W loggerze dodaj połączenie klastra DX (Telnet) z `127.0.0.1` i portem pokazanym w karcie
   (domyślnie 7300).
3. Wersja w przeglądarce potrzebuje do obu małego programu pomocniczego na Twoim komputerze,
   uruchamianego przez `cw-cli bridge`; strona pokazuje gotowe polecenie z przyciskiem
   **Kopiuj polecenie**.

<p align="center"><img src="../assets/screenshots/web-settings-radio-light.png" alt="Ustawienia, karta Radio: źródło częstotliwości radia, strojenie z waterfalla i serwer spotów" width="760"></p>

**Warto wiedzieć.** Znak trafia do loggera dopiero po dwukrotnym odczytaniu. Spoty z własnego
dekodera mogą zmienić Twoją kategorię w zawodach (Assisted). Dekoder nie nadaje i nie wysyła do
radia niczego poza strojeniem, o które poprosiłeś. Synchronizacji z radiem i spotów nie sprawdzono
jeszcze w długiej sesji z prawdziwym radiem i loggerem.

## SDR (eksperyment)

**Co daje.** Program potrafi dekodować IQ prosto z odbiornika SDR, w dwóch trybach: **Odbiornik**,
który działa jak odbiornik SSB (ustawiasz częstotliwość kropki i stroisz jedną stację), oraz
**Pasmo**, który znajduje każdy sygnał CW w paśmie SDR i dekoduje każdy osobno (do 32 naraz).
Możesz też nagrywać strumień IQ.

**Jak użyć** (program na komputer)

1. Zainstaluj SoapySDR i sterownik swojego odbiornika; program ich nie dołącza (kroki są w
   dokumentacji projektu).
2. Ustawienia, karta **SDR**: włącz odbiornik SDR, wybierz urządzenie i tryb, ustaw częstotliwość
   kropki w kHz, potem **Start**.
3. By wypróbować bez sprzętu, wybierz odbiornik **Demo**.

**Odbiorniki znane pomocnikowi.** Dla **RTL-SDR**, **Airspy R2 / Mini** i **Airspy HF+** (przez ich moduły SoapySDR)
pomocnik ma profil: uruchamia odbiornik z szybkością, którą ten potrafi (np. 2,4 MS/s dla RTL-SDR), sprowadza strumień do
szybkości roboczej, zanim zobaczy go program, i ustawia umiarkowane wzmocnienie, gdy nie ustawisz żadnego. Zwykły RTL-SDR
i Airspy R2 / Mini nie odbierają KF (poniżej ok. 24 MHz) bez konwertera, którym program nie steruje; Airspy HF+ odbiera.
**RTL-SDR Blog V3 i V4** pomocnik rozpoznaje po tekstach sprzętowych sterownika: V3 odbiera KF przez próbkowanie
bezpośrednie, które pomocnik włącza poniżej 24 MHz (a dla UKF wyłącza), V4 przez wbudowaną przetwornicę w górę, którą
obsługuje sterownik wydania „Blog” (użyj tego wydania). Próbkowanie bezpośrednie ma małą czułość i jest podatne na
aliasing i silne stacje spoza pasma, więc przed donglem warto dać filtr pasmowy lub dolnoprzepustowy. Nic z tego nie
uruchomiono jeszcze na prawdziwym urządzeniu.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-settings-sdr-light.png" alt="Ustawienia, karta SDR w programie: źródło, tryb, odbiornik, częstotliwość tarczy i wzmocnienie"></td>
    <td width="50%"><img src="../assets/screenshots/app-sdr-light.png" alt="Program z demonstracyjnym odbiornikiem SDR: pasek z tarczą, przyciski pasm i Nagraj IQ"></td>
  </tr>
</table>

**Warto wiedzieć.** **To eksperyment.** Działa na symulowanym odbiorniku i na plikach, ale nie
uruchomiono go jeszcze na prawdziwym urządzeniu. Na razie nie licz na niego. Dźwięk z programu SDR
przez wirtualny kabel audio działa jak każde inne wejście. Wersja w przeglądarce ma tylko tryb
Odbiornik, przez lokalny most.

## Ustawienia

Otwierasz je Ctrl+, a zamykasz Esc. Każda karta ma zwiniętą sekcję **Zaawansowane**.

| Karta | Co w niej jest |
|---|---|
| **Dźwięk** | Urządzenie wejściowe, kanał lewy, prawy lub suma, **Otwórz WAV…**, AFC, wyjście odsłuchu |
| **Dekoder** | Neuronowy (zalecany) lub klasyczny, ile kanałów w trybie **Wiele**, krok strojenia, ustawienia RTTY |
| **Kontekst** | **Kontekst**, **Poprawiaj na bieżąco**, zawody i wymiana, baza znaków |
| **Wygląd** | Rozmiar tekstu, motyw, język, waterfall, niepewne znaki, notatnik QSO, lista skrótów |
| **Mój znak i alarm** | Twój znak, alarmy, dźwięk, **Obserwowane znaki** |
| **Sesja** | Dziennik sesji, archiwum dźwięku, instalacja aplikacji z przeglądarki |
| **N1MM** | Port TNC, **Połącz**, **Wyślij test** |
| **Radio** | Źródło częstotliwości radia, strojenie kliknięciem, spoty |
| **SDR** | (program na komputer) odbiornik, tryb, kropka, wzmocnienie |

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-settings-light.png" alt="Okno Ustawień wersji w przeglądarce, karta Kontekst: katalog zawodów z uwagą o regulaminie"></td>
    <td width="50%"><img src="../assets/screenshots/app-settings-light.png" alt="Okno Ustawień programu na komputer, karta Kontekst"></td>
  </tr>
  <tr>
    <td align="center"><b>Wersja w przeglądarce</b></td>
    <td align="center"><b>Program na komputer</b></td>
  </tr>
</table>

Pierwsze uruchomienie pokazuje krótki samouczek w siedmiu krokach (znak, wejście dźwięku ze
sprawdzeniem poziomu, tryby, obszary pracy, niepewne odczyty, waterfall, RTTY). Możesz go pominąć
i wywołać ponownie z karty **O programie**.

## 16 języków

Cały interfejs, razem z samouczkiem i podpowiedziami, jest w 16 językach: angielski, polski,
niemiecki, francuski, hiszpański, włoski, portugalski (Portugalia i Brazylia), niderlandzki,
szwedzki, czeski, ukraiński, rosyjski, chiński, japoński i koreański. Wybierasz w Ustawieniach,
karta **Wygląd**; program startuje w języku systemu, a obie wersje mają te same teksty.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-lang-pl.png" alt="Wersja w przeglądarce po polsku"></td>
    <td width="50%"><img src="../assets/screenshots/web-lang-ja.png" alt="Wersja w przeglądarce po japońsku"></td>
  </tr>
  <tr>
    <td align="center"><b>Polski</b></td>
    <td align="center"><b>日本語</b></td>
  </tr>
</table>

## Motywy, wygląd i spokojny projekt

**Co daje.** Ekran, przy którym da się wytrzymać długie zawody czy nocną sesję: motyw ciemny,
jasny, nocny i wysokiego kontrastu, paleta czytelna przy zaburzeniach widzenia barw oraz
**spokojny wygląd** (domyślny) z jednym zestawem odstępów i rozmiarów pisma w obu wersjach.
Tekst i obramowania sprawdzono pod kątem kontrastu WCAG 2.2 AA we wszystkich czterech motywach.
Znaczenie niosą też kształty, nie tylko kolory (na przykład we wskaźniku stanu).

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-contest-light.png" alt="Obszar Contest w jasnym motywie"></td>
    <td width="50%"><img src="../assets/screenshots/app-contest-dark.png" alt="Obszar Contest w ciemnym motywie"></td>
  </tr>
  <tr>
    <td align="center"><b>Jasny</b></td>
    <td align="center"><b>Ciemny</b></td>
  </tr>
</table>

**Jak użyć.** Ustawienia, karta **Wygląd**: **Motyw** (ciemny, jasny, systemowy, wysoki kontrast,
nocny), paleta czytelna dla osób z zaburzeniami widzenia barw oraz wyglądy waterfalla opisane
[wyżej](#waterfall-widoki-i-wyglądy).

Pierwszy element paska stanu zawsze mówi, co robi program, jednym słowem i symbolem: zatrzymany,
odbiór, czekam na sygnał (przez 10 sekund nie zdekodowano znaku), przesterowanie (szczyt powyżej
−1 dBFS w ostatnich 2 sekundach) albo odtwarzanie pliku.

<p align="center"><img src="../assets/screenshots/web-status-light.png" alt="Pasek stanu mówi jednym słowem i symbolem, czy program odbiera, czeka na sygnał, czy jest przesterowany" width="760"></p>

## Tryb paska

**Co daje.** Zwęża program do wąskiego paska z najnowszymi słowami, tempem i poziomem, tak że
mieści się tuż nad albo pod oknem wpisów loggera.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-bar.png" alt="Program na komputer jako wąski pasek zawsze na wierzchu"></td>
    <td width="50%"><img src="../assets/screenshots/web-bar.png" alt="Wersja w przeglądarce jako pasek"></td>
  </tr>
  <tr>
    <td align="center"><b>Program na komputer</b>: zawsze na wierzchu</td>
    <td align="center"><b>Wersja w przeglądarce</b>: ten sam pasek</td>
  </tr>
</table>

**Jak użyć**

1. Naciśnij **Pasek** (Ctrl+.) i ustaw go obok loggera.
2. Aby wrócić, naciśnij ponownie Ctrl+. albo przycisk na pasku.
3. W programie pełne okno możesz też trzymać na wierzchu (Ctrl+T).

**Warto wiedzieć.** W Chrome i Edge pasek w przeglądarce otwiera się jako osobne małe okno na
wierzchu; inne przeglądarki składają stronę w pasek w miejscu. W obszarze Contest pasek pokazuje
następną stację z kolejki. Gdy fokus ma logger, klawisze kolejki nie docierają do dekodera.

## Układ na telefon

Wersja w przeglądarce ma układ dla wąskich okien (do 600 px): większe cele dotykowe (co najmniej
44 na 44 px), ustawienia za przyciskiem z kołem zębatym i pasek stanu zawijany do drugiego rzędu.

<p align="center"><img src="../assets/screenshots/web-phone-light.png" alt="Wersja w przeglądarce na telefonie: duże przyciski, obszary, waterfall i zdekodowany tekst" width="300"></p>

**Warto wiedzieć.** Zmierzono to w przeglądarce w rozmiarach telefonu; na prawdziwych telefonach
nie testowano, a obsługiwane przeglądarki to nadal Chrome i Edge na komputerze. Program na
komputer nie ma układu na telefon.

## Skróty klawiszowe

Skróty nie działają, gdy fokus ma pole tekstowe. Ta sama lista jest w Ustawieniach, karta **Wygląd**.

| Klawisz | Działanie |
|---|---|
| Ctrl+Shift+Enter | Start/Stop |
| Ctrl+F1 | O programie |
| Ctrl+Backspace | Wyczyść tekst |
| Ctrl+, | Ustawienia |
| Ctrl+1/2/3/4 lub Alt+1/2/3/4 | Obszar: Ragchew / Contest / DX / Nauka |
| Ctrl+. | Pasek (małe okno, na wierzchu, gdy system na to pozwala) |
| Ctrl+M | Jeden sygnał / wiele sygnałów |
| Ctrl+Y | CW / RTTY |
| Ctrl+B | Oznacz ostatnie 15 s jako źle zdekodowane |
| Ctrl+Shift+B | To samo, z wpisaniem właściwego tekstu |
| Ctrl+Shift+C | Kopiuj najnowszy znak wywoławczy |
| X | Zamień stację prowadzącą i wołającego |
| Strzałki ←/→ | Częstotliwość −/+ 10 Hz |
| Shift+Strzałki ←/→ | −/+ 50 Hz |
| PgUp/PgDn | Częstotliwość SDR +/− 1 kHz (Shift: 10 kHz) |
| End | Na koniec tekstu |
| Ctrl +/−/0 | Rozmiar tekstu |
| + / − | Szybkość waterfalla |
| Z | Magiczne zaznaczenie: zaznacz fragment waterfalla, odsłuchaj i odczytaj ponownie (strzałki przesuwają, Shift+strzałki zmieniają rozmiar, Enter, Spacja, S, Esc) |
| [ / ] | Opóźnienie odsłaniania w Nauce |
| R | Pokaż cały tekst w Nauce |
| , | Powtórz ostatnie sekundy dźwięku w Nauce |
| W | Powtórz od ostatniego słowa w Nauce |
| P | Pauza lub wznowienie dźwięku w Nauce |
| L | Z powrotem na żywo w Nauce |
| O | Pętla ostatniego fragmentu w Nauce (koniec: O, Esc albo L) |
| 1–4 | Odpowiedź w quizie w Nauce (Esc zamyka) |
| S | Prędkość powtórki w Nauce (100, 75, 50, 35 %) |
| N | Następna propozycja (Contest) |
| F | Przypnij albo odepnij wybraną stację (Contest) |
| K | Pomiń wybraną stację do jej następnego CQ (Contest) |
| H | Słuchaj wybranej stacji (ton programu, bez radia) (Contest) |
| B | Wróć do poprzedniego wyboru (Contest) |
| Plik IQ | Strzałki przesuwają widok, + i − zmieniają skalę czasu, [ i ] skalę pasma, 0 cały plik, Home początek, End znacznik, Spacja odtwarzanie / pauza |

## Prywatność

- Program na komputer **sam nie łączy się z siecią**. Z innymi programami rozmawia tylko to, co
  sam włączysz: port szeregowy dla N1MM, lokalne łącze z radiem i lokalny serwer telnet dla
  loggera (nasłuchuje tylko na Twoim komputerze, domyślnie wyłączony).
- Wersja w przeglądarce wczytuje pliki raz; potem działa też bez sieci. **Dźwięk i tekst nigdy
  nie opuszczają Twojego komputera**: wszystko jest dekodowane w przeglądarce.
- Nic nie uczy się na Twoich nagraniach. Jeśli chcesz pomóc, wyślij krótkie nagranie ze
  [zgłoszeniem problemu](https://github.com/SP9EPS/modern-cw-decoder/issues).
- Pliki sesji zostają na Twoim dysku i zawierają znaki innych stacji.

---

[Wróć do README](../README.pl.md) · [Tryby i obszary pracy](modes.md) · [N1MM Logger+](n1mm.md) · [FAQ](faq.md)
