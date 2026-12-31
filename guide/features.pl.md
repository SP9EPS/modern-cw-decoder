# Podręcznik funkcji

[Wróć do README](../README.pl.md) · [English](features.md) · **Polski**

Wszystko, co potrafi Modern CW Decoder, z punktu widzenia operatora przy radiu: co daje każda
funkcja, jak jej użyć i gdzie są jej granice. Program na Windows i wersja w przeglądarce mają
ten sam układ, te same przyciski i te same skróty; gdy któraś się różni, tekst o tym mówi.
Nazwy przycisków podajemy tak, jak widać je w polskim interfejsie. Pozostałe przewodniki
(jak program czyta CW, tryby, N1MM, SDR, FAQ) są po angielsku.

> **Najważniejsza nowość: Nauka uczy na żywym paśmie, nie na symulacji.** Większość trenażerów
> CW gra wygenerowany tekst. Tu ćwiczysz na stacjach, które nadają w tej chwili, z prawdziwym
> szumem, QSB i prawdziwymi „fistami”, a dekoder jest Twoim kluczem odpowiedzi. Szczegóły w
> rozdziale [Nauka](#nauka-ćwicz-czytanie-cw-na-żywym-paśmie).

Wszystkie zrzuty ekranu pokazują sygnały symulowane, a znaki wywoławcze to tylko przykłady. Na zrzutach
jest angielski interfejs albo ten, który wskazuje podpis.

## Spis treści

| | |
|---|---|
| **Słuchanie i dekodowanie** | [Jeden, Wiele i RTTY](#jeden-wiele-i-rtty) · [Strojenie i AFC](#strojenie-i-afc) · [Waterfall](#waterfall-widoki-i-wyglądy) · [Przybliżanie](#przybliżanie-waterfalla) · [Litery na waterfallu](#litery-na-waterfallu) |
| **Zrozumieć tekst** | [Kontekst i podpowiedzi znaków](#kontekst-podpowiedzi-znaków-i-alternatywne-odczyty) · [Druga opinia](#druga-opinia) · [Alarmy](#alarm-własnego-znaku-i-obserwowane-znaki) · [Transkrypt](#transkrypt) |
| **Obszary pracy** | [Ragchew, Contest, DX](#obszary-pracy-ragchew-contest-i-dx) · [Nauka](#nauka-ćwicz-czytanie-cw-na-żywym-paśmie) |
| **Zawody** | [Następne stacje](#następne-stacje) · [Radar i Smart S&P](#radar-zawodów-i-smart-sp) · [Regulamin](#regulamin-zawodów) · [Miejsce na CQ](#miejsce-na-cq) · [Magiczne zaznaczenie](#magiczne-zaznaczenie-i-lupa) · [Zawody RTTY](#zawody-rtty) |
| **DX** | [Gdzie DX naprawdę słucha](#gdzie-dx-naprawdę-słucha) · [Powtórka z DX-a](#powtórka-z-dx-a) |
| **Logger, radio, SDR** | [N1MM i port TNC](#n1mm-logger-i-port-tnc) · [Dane z N1MM](#dane-z-n1mm-logger) · [Sprawdzenie logu](#sprawdzenie-logu-po-zawodach) · [Radio i spoty](#spoty-dla-loggera-i-synchronizacja-z-radiem) · [SDR](#sdr) · [SDR w tle](#sdr-w-tle) |
| **Wygoda** | [Pliki i nagrywanie](#pliki-i-nagrywanie) · [Ustawienia](#ustawienia) · [Języki](#16-języków) · [Motywy i spokojny wygląd](#motywy-i-spokojny-wygląd) · [Tryb paska](#tryb-paska) · [Telefon](#układ-na-telefon) · [Skróty](#skróty-klawiszowe) · [Prywatność](#prywatność) |

---

## Jeden, Wiele i RTTY

Na górnym pasku są dwa niezależne wybory. Pierwszy: **co dekodować**: **Jeden** sygnał,
**Wiele** sygnałów albo **RTTY**. Drugi: **jaką pracę prowadzisz**, czyli obszar pracy
(zobacz [niżej](#obszary-pracy-ragchew-contest-i-dx)). Zmieniasz je w każdej chwili, a
tekst, który już masz, zostaje.

| Tryb | Co daje |
|---|---|
| **Jeden** | Dekoduje sygnał na ustawionej częstotliwości, w najlepszej jakości. Codzienna praca, jedno QSO naraz. Jedyny tryb, który wysyła tekst do N1MM. |
| **Wiele** | Znajduje każdy sygnał CW w paśmie audio i daje mu osobny kanał z częstotliwością, tempem i tekstem: domyślnie do 16 kanałów, od 1 do 32 w Ustawieniach, karta Dekoder. Dobry do podglądu fragmentu pasma. |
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
wymaga ustawiania tempa. Jest przygotowany na 8 do 50 WPM. Dekoder RTTY to klasyczny demodulator, który
śledzi poziom każdego z dwóch tonów, więc zaniki selektywne mniej mu szkodzą.

**Warto wiedzieć.** **Wiele** to tryb pomocniczy: na zatłoczonym paśmie mogą pojawić się
zdublowane lub śmieciowe kanały, a w wielu zawodach dekodowanie kilku sygnałów naraz oznacza
dekoder wielokanałowy (zobacz [Regulamin zawodów](#regulamin-zawodów)). Tekst bywa błędny także
tam, gdzie nie ma `?`.

## Strojenie i AFC

**Co daje.** Stroisz wzrokiem: waterfall pokazuje, gdzie są sygnały, kliknięcie ustawia
dekoder na jednym z nich, a automatyczne dostrajanie (**AFC**) podąża za małym dryfem, więc
uciekająca stacja Ci nie zginie.

<p align="center"><img src="../assets/screenshots/web-wf-vertical.png" alt="Waterfall z pięcioma sygnałami: przy każdym odczytane słowa i podpis ze znakiem stacji" width="760"></p>

**Jak użyć**

1. Kliknij sygnał na waterfallu. Znacznik przeskakuje na niego i przyciąga do najbliższego toru
   (w zasięgu około 30 Hz).
2. Dostrój klawiszami **←** i **→** (10 Hz; z Shiftem 50 Hz), kółkiem myszy albo w polu
   **Częstotliwość**. Krok ustawisz w Ustawieniach, karta Dekoder.
3. **AFC** (automatyczne dostrajanie) włączysz i wyłączysz w Ustawieniach, karta Dźwięk; tam też
   ustawisz zakres, w którym może podążać (w wersji w przeglądarce: karta Dekoder).
4. Prawy przycisk myszy na waterfallu otwiera menu: słuchaj tutaj, kopiuj częstotliwość,
   Magiczne zaznaczenie.

**Czyj to sygnał?** Podpis przy sygnale to znak stacji, którą tam teraz słychać, a nie tej, którą ona woła. Znak
odczytany tylko raz ma `?`. Stacja ustawiona w obszarze DX ma oznaczenie **DX**. Gdy radio jest połączone z komputerem
([Synchronizacja z radiem](#spoty-dla-loggera-i-synchronizacja-z-radiem)) i kręcisz jego gałką, znaki przesuwają się razem ze
swoimi stacjami.

**Warto wiedzieć.** Używalny zakres tonu to 200 do 3500 Hz; kliknięcie poza nim program odrzuca z
podpowiedzią. Pierwszy odczyt może zgubić pierwszą literę po długiej ciszy; [druga opinia](#druga-opinia) potrafi
ją przywrócić.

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
  <tr>
    <td width="33%"><img src="../assets/screenshots/web-look-viridis.png" alt="Wygląd waterfalla Viridis"></td>
    <td width="33%"><img src="../assets/screenshots/web-look-paper.png" alt="Wygląd waterfalla Papier"></td>
    <td width="33%"><img src="../assets/screenshots/web-look-ridges.png" alt="Wygląd waterfalla Grzbiety"></td>
  </tr>
  <tr>
    <td align="center"><b>Viridis</b></td>
    <td align="center"><b>Papier</b></td>
    <td align="center"><b>Grzbiety</b></td>
  </tr>
</table>

**Jak użyć**

1. Przeciągnij dolną krawędź waterfalla, aby obraz był wyższy albo niższy. Każdy obszar pracy
   pamięta swoją wysokość.
2. Otwórz Ustawienia (Ctrl+,), karta **Wygląd**. Wybierz **Kierunek waterfalla**: pionowy lub poziomy.
3. Wybierz **Wygląd waterfalla**. Jest ich dziesięć: Klasyk (domyślny), Lód, Żar, Neon, Bursztyn CRT,
   Zielony fosfor, Viridis, Zorza, Papier (jasne tło, na dzień) i Grzbiety.
4. Wybierz gotowy zestaw w **Gotowe zestawy**: **Spokojna**, **Żywa** albo **Retro CRT**
   (przewijanie, wygasanie starych wierszy, poświata, błysk na krawędzi, gdy stacja kluczuje).
5. Zostaw **Auto** włączone: szum pozostanie ciemny, a sygnały będą się wyróżniać niezależnie od
   wzmocnienia odbiornika. **Kontrast waterfalla** i **Jasność waterfalla** ustawisz według gustu.
6. **Zakres waterfalla** ogranicza obraz do całego pasma, szerokiego CW albo wąskiego CW.
   Klawisze **+** i **−** zmieniają szybkość przewijania.

**Warto wiedzieć.** Program ma te same widoki i ustawienia. W trybie **Wiele** poziomy waterfall
ma kartę na każdy kanał.

### Przybliżanie waterfalla

Dwie stacje blisko siebie? Przytrzymaj Ctrl i pokręć nad nimi kółkiem myszy (na telefonie rozsuń dwa palce), aż każda będzie
miała własny ślad; najbliższy widok ma 100 Hz szerokości. Przeciągnij obraz, żeby przesunąć się po paśmie. To samo robią
przyciski **−** i **+**, Ctrl+↑ / Ctrl+↓ i Ctrl+← / Ctrl+→, a **Przybliż tutaj** w menu prawego przycisku pokazuje od razu
200 Hz. Strzałka przy krawędzi wraca do słuchanej stacji, a Ctrl+Home albo przycisk zakresu kończy przybliżenie. Klik nadal
stroi. Z bliska ślady są ostrzejsze w częstotliwości, ale mniej ostre w czasie, więc pojedyncze kropki się zlewają.
Obraz całego pasma (odbiornik SDR w trybie „Pasmo”, program) przybliża się tak samo, do 1 kHz; Ctrl+Home pokazuje tam całe pasmo.

<p align="center"><img src="../assets/screenshots/web-zoom-light.png" alt="Ta sama chwila dwa razy: w całym paśmie dwie stacje odległe o 50 Hz tworzą jedną wiązkę, przy szerokości 200 Hz każda ma własny ślad i obok niego swoje słowa" width="760"></p>

<p align="center">Dwie stacje odległe o 50 Hz: w całym paśmie (u góry) i po <b>Przybliż tutaj</b> (na dole).</p>

Przegapiony znak? Zatrzymaj obraz przyciskiem pauzy pod nim albo klawiszem **T** i cofnij się o około cztery minuty, przeciągając go wzdłuż czasu albo dwoma
przyciskami, które mówią, o ile przesuwają, np. **−16 s** i **+16 s** (przytrzymany powtarza); dekoder pracuje dalej (obrazu całego pasma w trybie „Pasmo” nie da się zatrzymać). Ramka i napis mówią, że obraz stoi; **Na żywo**, **T**, Esc albo klik w obraz wracają. Przy synchronizacji z radiem zatrzymany obraz zachowuje kHz ze swojej chwili, a strojenie z niego znów znajduje stację.

<p align="center"><img src="../assets/screenshots/web-back-light.png" alt="Zatrzymany waterfall z pięcioma stacjami w zawodach: ramka wokół obrazu, w rogu napis, że obraz kończy się 1:04 temu, przy każdym śladzie odczytane słowa, a pod spodem przyciski Na żywo, −8 s i +8 s" width="760"></p>

<p align="center">Obraz zatrzymany i cofnięty o około minutę; <b>Na żywo</b> wraca.</p>

### Litery na waterfallu

**Co daje.** Od razu widać, co nadaje która stacja: odczytane litery stoją na obrazie, przy sygnale, z którego
pochodzą. W widoku poziomym każda litera leży na swoich kropkach i kreskach. W pionowym obok śladu stacji stoją całe słowa.
Oba widoki są na dwóch zrzutach na początku tego rozdziału.

- Znaki wywoławcze mają własny kolor, litery niepewne są blade i pochylone, a Twój znak jest w ramce.
- Kliknięcie słowa działa na jego stację, tak samo jak kliknięcie śladu jej sygnału.
- Gdy [druga opinia](#druga-opinia) poprawi tekst, zmieniają się też litery na obrazie.

**Jak użyć.** Litery są włączone od początku. Przełącznik **Litery na waterfallu** jest w Ustawieniach, karta **Wygląd**.

**Warto wiedzieć.** Liter nie ma w obszarze Nauka (zdradzałyby odpowiedź), w RTTY ani w pionowym wyglądzie
**Grzbiety**.

## Kontekst, podpowiedzi znaków i alternatywne odczyty

**Co daje.** Doświadczony operator czyta rytm i kontekst; dekoder też. Kilka sekund po pierwszym odczycie
model językowy i baza znaków Super Check Partial (SCP) mogą poprawić tekst. **Zmienione litery i cyfry są
podkreślone, a pierwszy odczyt takiego słowa zobaczysz po najechaniu myszą.** Dodany, usunięty albo przesunięty odstęp nie ma oznaczenia.

<p align="center"><img src="../assets/screenshots/web-corrected-light.png" alt="Dwa znaki i numer poprawione po chwili: zmienione litery i cyfra są podkreślone, a pierwszy odczyt pokazuje się po najechaniu myszą" width="760"></p>

- **Poprawione litery** mają pomarańczowe podkreślenie; po najechaniu (na telefonie: po dotknięciu) zobaczysz pierwszy odczyt.
- **Oznaczenia znaków wywoławczych**: **√** znaczy, że znak jest w bazie SCP, **≈** że jest w niej bardzo podobny; lista
  ostatnich znaków pokazuje kraj i to, ile razy znak usłyszano.
- **Niepewne litery** są szare, nieczytelne zamieniają się w `?`, a drugi wybór dekodera można
  pokazać jako małą podniesioną literę albo w podpowiedzi.
- **Strefy zawodów**: w obszarze Contest karta wymiany oznacza strefę, która nie pasuje do kraju znaku. Strefa zgodna nie ma oznaczenia.
- **Znak słyszany wcześniej**: gdy karta odczytała znak, którego nie ma w bazie, a wcześniej słychać tu było podobny, różny o jedną lub dwie litery,
  karta pokazuje ten wcześniejszy, z kropkami pod spodem. To, co odczytała tym razem, stoi pod nim małym drukiem.

**Jak użyć**

1. Ustawienia, karta **Kontekst**: włącz **Kontekst** i wybierz zawody (**Zawody**) oraz format wymiany.
2. W obszarze Ragchew zostaw włączone **Poprawiaj na bieżąco**: tekst jest poprawiany, gdy stacja
   jeszcze nadaje (do około 12 sekund wstecz). Program korzysta przy tym z modelu tego, jak rozmawiają krótkofalowcy, i z
   listy zwykłych słów i skrótów CW.
3. Zostaw włączoną **Drugą opinię** (następny rozdział).
4. W karcie **Wygląd** wybierz, jak oznaczać niepewne litery, czy alternatywne odczyty pokazywać
   w podpowiedzi czy w tekście i czy przygaszać nadania o niskiej pewności.
5. Kliknij znak w tekście, na liście **Znaki wywoławcze** albo na karcie, by go skopiować;
   Ctrl+Shift+C kopiuje najnowszy.

**Warto wiedzieć.** Kontekst działa z dekoderem neuronowym (model Machine Learning), nie z
klasycznym. RTTY ma oznaczenia znaków, a jeśli chcesz spróbować, także własne poprawianie tekstu (zobacz
[Zawody RTTY](#zawody-rtty)). Poprawiony tekst to propozycja: sprawdzaj znaki i wymiany, na których Ci zależy.

## Druga opinia

**Co daje.** Gdy sieć neuronowa nie jest pewna tekstu, drugi dekoder, zbudowany zupełnie inaczej, czyta go jeszcze raz
z dźwięku i poprawia po kilku sekundach, jeszcze w trakcie nadawania. Na prawdziwych nagraniach z zawodów znak
stacji wołającej był dzięki niej w tekście w 64,9% łączności z logów, a bez niej w 58,7%. Jak to działa i co dała każda jej
część, opisuje osobny przewodnik (po angielsku): [How it reads CW](how-it-reads.md).

<p align="center"><img src="../assets/screenshots/app-second-opinion-light.png" alt="Druga opinia w obszarze Contest: zmienione litery podkreślone w tekście, a na karcie wymiany podkreślony nowy numer i obok mały, przekreślony pierwszy odczyt" width="860"></p>

**Co widać**

| Na ekranie | Co to znaczy |
|---|---|
| **Pomarańczowe podkreślenie** w tekście | Ta litera lub cyfra została zmieniona albo dodana po pierwszym odczycie. Po najechaniu myszą podpowiedź mówi **druga opinia** i pokazuje, co stało tu wcześniej (przy słowie, które przyszło w dwóch kawałkach, tylko zmieniony kawałek); na telefonie dotknij litery. Dodany, usunięty albo przesunięty odstęp nie ma oznaczenia. |
| Mały napis **szum**, a wewnątrz wiersza **…** | Druga opinia uznała, że nikt tam nie nadawał, i zabrała tekst. Po najechaniu zobaczysz, co tam stało. Ten napis nie jest kopiowany razem z tekstem. |
| **1. odczyt** obok tytułu karty wymiany albo karty DX | Coś na karcie czeka jeszcze na drugą opinię. |
| **✓ G4XYA ≠ G4XYZ?** w miejscu tego tytułu, drugi znak na pomarańczowo | Program na komputer z [danymi z N1MM](#dane-z-n1mm-logger): w logu masz G4XYA, a druga opinia czyta G4XYZ. Sprawdź wpis w logu. |
| Podkreślona wartość na karcie, a obok mała i przekreślona | Zmieniła ją druga opinia. Przekreślone jest to, co karta pokazywała wcześniej. |
| **Kropki** pod znakiem na karcie, na liście kanałów albo w wierszu zamiast karty | Ten znak słychać tu było wcześniej; tym razem karta odczytała inny, różny o jedną lub dwie litery. Ten odczytany stoi pod spodem małym drukiem, a w wierszu zamiast karty obok; na liście kanałów zobaczysz go po najechaniu myszą. **Następne stacje** zostają przy znaku odczytanym, a pod nim piszą `karta: DL1ABC`. |
| **czekam na drugą opinię…** na liście znaków albo blady **…** przy jej tytule | Program odczytał znak, którego druga opinia jeszcze nie sprawdziła. |
| **(druga opinia)** na pasku alarmu | Twój dokładny znak ma dopiero druga opinia (zobacz [Alarmy](#alarm-własnego-znaku-i-obserwowane-znaki)). |

**Co na nią czeka, a co nie**

| Część programu | Co bierze |
|---|---|
| Tekst na ekranie, litery na waterfallu | od razu pierwszy odczyt, potem w jego miejscu poprawki |
| Karta wymiany, karty kanałów, karta DX, Radar | od razu pierwszy odczyt, potem w jego miejscu tekst końcowy |
| Lista znaków, Notatnik QSO, spoty dla loggera | tylko tekst końcowy: kilka sekund później, przy całym paśmie do minuty |
| Alarm Twojego znaku i znaków obserwowanych | dzwoni przy pierwszym odczycie i jeszcze raz, gdy dokładny znak ma dopiero druga opinia |
| Tekst dla N1MM Logger+, ćwiczenie w Nauce (oprócz quizu), film z powtórki | tylko pierwszy odczyt |
| Dziennik sesji | jedno i drugie: pierwszy odczyt tak, jak przychodził, a po nim każdą poprawkę |

Przy włączonej drugiej opinii kawałek znaku (`DL6`, `5NT`) trafia na listę dopiero wtedy, gdy program usłyszy go drugi raz. Za
kawałek uważa to, co ma najwyżej trzy litery i cyfry i czego nie ma w bazie. Wyjątkiem jest układ litera, cyfra, litera:
krótki znak, taki jak `K1A`, jest na liście od razu.

Gdy skopiujesz wartość, której druga opinia jeszcze nie sprawdziła, pasek stanu to dopisze: `skopiowano DL1ABC (pierwszy odczyt)`.
Tak samo przy znaku z kropkami: `skopiowano DL1ABC (słyszany wcześniej; karta odczytała DL1ABD)`.
Do schowka trafia sam znak.

**Jak użyć**

1. Nic nie trzeba robić: druga opinia jest włączona od początku, we wszystkich obszarach, dla CW z dekoderem neuronowym i
   włączonym kontekstem.
2. Wyłączysz ją w Ustawieniach, karta **Kontekst**, **Druga opinia**. Lista znaków, notatnik i spoty biorą wtedy od razu
   pierwszy odczyt.

**Warto wiedzieć**

- **W rozmowie** wie, jak rozmawiają krótkofalowcy. Przy włączonym **Poprawiaj na bieżąco** drugi dekoder czyta jeszcze raz
  także te teksty z klucza sztorcowego i buga, których pierwszy był pewny, bo odstępy są w nich często błędne. Pamięta też
  znaki podane w rozmowie: zła kopia może stać się jednym z nich, znak rozcięty przez wolną rękę jest zapisany jako jedno
  słowo, a `CQCQDE` jest dzielone.
- **Czekaj dłużej, popraw dokładniej** (Ustawienia, karta **Kontekst**; domyślnie wyłączone): w rozmowie z jedną stacją
  program czeka na 2 sekundy dźwięku więcej. W symulatorze jest wtedy mniej błędów (1,53 zamiast 1,61 na 100 znaków), ale
  każda poprawka przychodzi o ok. 1 sekundę później. Działa w obszarze Ragchew, gdy na pasku wybrano **Jeden** i
  włączone są **Poprawiaj na bieżąco** i **Druga opinia**.
- Czyta kawałkami, co kilka sekund, jeszcze w trakcie nadawania; w rozmowie zwykle co 8–10 sekund, a wcześniej tam, gdzie
  tekst jest bardzo niepewny. Tak samo w trybie **Wiele**: na symulowanym paśmie znak stacji jest tam poprawiony po ok. 3 sekundach. Przy dekodowaniu całego pasma naraz (tryb **Pasmo**, plik IQ) czyta
  po końcu nadania: stację, która nadaje bez przerw, mniej więcej raz na minutę.
- **Woli znaki, które zna.** Znak spoza bazy może zamienić się w podobny z bazy. W rozmowie znak może się też zamienić w
  podobny, podany wcześniej, także spoza bazy i wtedy źle odebrany, a czasem zostać rozcięty albo sklejony. Poza zawodami i DX
  dekoder oczekuje tylko znaków słyszanych na pasmach w ostatnim roku, także przy własnym pliku MASTER.SCP. Zanim wpiszesz do logu znak, którego się nie
  spodziewasz, zobacz pierwszy odczyt.
- **Kosztuje czas procesora:** około 0,12 s jednego rdzenia na nadanie długości 10 sekund, a w trybie **Wiele** tyle na każdą stację. Program oddaje jej najwyżej połowę
  procesora; kawałek, na który w ciągu pół sekundy (w trybie **Wiele**: 3 sekund) nie przyjdzie kolej, zostaje przy pierwszym odczycie, a tekst na żywo
  na nią nie czeka. Najwięcej kosztuje zaszumione pasmo w nocy, bo szum też jest czytany. Gdy komputer jest wolny albo
  wentylator robi się głośny, wyłącz ją.
- W wersji w przeglądarce czyta w tle, tak jak w programie: tekst i waterfall w tym czasie idą dalej. Gdy komputer jest na nią
  za wolny, strona pomija część poprawek i o tym mówi; dźwięk nie ginie.
- **Inne języki.** W obszarze Ragchew, przy **Jeden** i **Poprawiaj na bieżąco**, rozpoznaje, że stacja nadaje po polsku, niemiecku, czesku, fińsku,
  hiszpańsku, włosku albo francusku, i czyta z modelem tych języków ([co to dało](how-it-reads.md#conversations-in-seven-more-languages), po angielsku).
- **Za filtrem CW odbiornika** czyta do około 150 Hz. Za węższym nie słychać obok stacji szumu, z którym mogłaby ją
  porównać, więc zostaje pierwszy odczyt.
- W RTTY drugiej opinii nie ma. Plik IQ czyta z nią program, a strona bez niej. Tryb **Pasmo** odbiornika SDR zachowuje
  ustawienie, z którym został uruchomiony.

## Alarm własnego znaku i obserwowane znaki

**Co daje.** Nie musisz wpatrywać się w ekran. Gdy ktoś woła Twój znak, pojawia się pasek alarmu,
jeśli chcesz, z dźwiękiem i migającą ikoną na pasku zadań. Są trzy rodzaje: Twój znak, być może
Twój znak (o jeden znak różnicy) i fragment (np. `SP9?`). Ten sam alarm działa dla
dowolnych obserwowanych znaków, na przykład ekspedycji DX.

<p align="center"><img src="../assets/screenshots/app-dx-light.png" alt="Obszar DX w programie: karta DX i własny znak operatora podświetlony w tekście, na liście i wśród obsłużonych stacji" width="760"></p>

<p align="center"><img src="../assets/screenshots/web-alarm-light.png" alt="Alarm własnego znaku: pasek TWÓJ ZNAK nad waterfallem i znak podświetlony w tekście; obok karta DX z częstotliwością, na której słucha" width="760"></p>

**Jak użyć**

1. Kliknij pole znaku na górnym pasku i wpisz swój znak albo użyj Ustawień, karta **Mój znak i alarm**.
2. Tam wybierz rodzaje alarmu, włącz **Dźwięk alarmu** i sprawdź go przyciskiem **Próba**, a inne
   znaki wpisz w **Obserwowane znaki** (np. `3Y0J, ZL7DX`).
3. Gdy pojawi się alarm, naciśnij Esc, by go zamknąć. Dawne alarmy są na liście **Alarmy**;
   kliknięcie jednego przewija transkrypt w to miejsce.
4. **Powtórka** na pasku alarmu robi z tej łączności krótki film ([Powtórka z DX-a](#powtórka-z-dx-a)).

**Gdy Twój znak ma dopiero druga opinia.** Alarm nie czeka: dzwoni przy pierwszym odczycie. Jeśli pierwszy odczyt nie miał nic albo
miał tylko coś podobnego, a [druga opinia](#druga-opinia) znajdzie Twój dokładny znak, alarm dzwoni jeszcze raz. Na pasku stoi
wtedy **(druga opinia)** i to, jak dawno Cię wołano (`15 s temu`), a **Pokaż** prowadzi w to miejsce tekstu. Na liście
**Alarmy** jedno wywołanie ma jeden wiersz, nie dwa.

<p align="center"><img src="../assets/screenshots/app-alarm-second-light.png" alt="Alarm drugiej opinii: pasek TWÓJ ZNAK (druga opinia) z czasem, który minął od wywołania, i przyciskiem Pokaż" width="760"></p>

**Warto wiedzieć.** Własne nadawanie nie wywołuje alarmu. Dźwięk może iść na osobne urządzenie
wyjściowe, jeśli je wybierzesz, a alarm działa także w zminimalizowanym oknie. Gdy nie ma wyjścia dźwięku, program mówi, że
alarmu nie słychać.

## Transkrypt

**Co daje.** Czytelna kopia tego, co odebrano: każde nadanie to osobny akapit z godziną UTC, a
części mają kolory: znaki wywoławcze, słowa rutynowe (`CQ`, `TEST`, `TU`), raporty i numery.
Na CW w obszarze Contest także każde `CQ`, każde `TU` i każda zmiana stacji zaczyna nową linię: w trybie **Jeden**, a w trybie **Wiele** po wybraniu jednego kanału. (Dwie stacje w odstępie
krótszym niż ok. 0,6 s mogą zostać w jednej linii.) Dopóki tekst jest pusty, pole mówi, jak zacząć, i ostrzega, gdy nie
ma dźwięku.

**Jak użyć**

1. Przewiń w górę w każdej chwili; widok nie skacze, gdy przychodzi tekst, a licznik
   **nowe** (albo klawisz End) przeniesie Cię na dół.
2. Kliknij znak, by go skopiować (pasek stanu pisze `skopiowano DL1ABC`). Najnowsze są na liście **Znaki wywoławcze** nad
   tekstem; gdy ruszasz po niej myszą, lista stoi w miejscu, więc znak, w który celujesz, nie ucieknie.
3. **Kopiuj wszystko** kopiuje cały tekst; **Pobierz .txt** zapisuje go z godzinami.
4. **Wyczyść** (Ctrl+Backspace) opróżnia transkrypt; **Cofnij** przywraca go w ciągu 10 sekund.
5. Rozmiar tekstu: Ctrl i **+** lub **−**, Ctrl+0 przywraca domyślny (jest też suwak w Ustawieniach).
6. Ctrl+B oznacza ostatnie 15 sekund jako źle zdekodowane; Ctrl+Shift+B pozwala wpisać, co naprawdę
   nadano. To najlepszy materiał do zgłoszenia problemu.

<p align="center"><img src="../assets/screenshots/web-click-copies.png" alt="Kliknięcie znaku DL1ABC na liście Znaki wywoławcze: pasek stanu pokazuje, że skopiowano DL1ABC" width="760"></p>

**Warto wiedzieć.** Przygaszenia, oznaczenia i linie zawodów są tylko na ekranie: kopia, plik i N1MM dostają zwykły tekst, jeden
akapit na nadanie.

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
    <td align="center"><b>Ragchew</b>: nadania i Notatnik QSO</td>
    <td align="center"><b>DX</b>: z kim DX pracuje i gdzie słucha</td>
  </tr>
  <tr>
    <td colspan="2"><img src="../assets/screenshots/app-contest-light.png" alt="Obszar Contest: zdekodowane wymiany, lista znaków i karta wymiany"></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><b>Contest</b>: karta wymiany, następne stacje, lista znaków i Radar</td>
  </tr>
</table>

| Obszar | Co daje |
|---|---|
| **Ragchew** | Transkrypt podzielony na nadania. Karta **Notatnik QSO** wyławia z tekstu imię, QTH, RST, sprzęt, moc, antenę, pogodę i wiek. |
| **Contest** | Na górze to, kogo zawołać ([Następne stacje](#następne-stacje)). Pod spodem karta **Wymiana** z CALL, RST i strefą, numerem kolejnym lub innym polem, dla stacji prowadzącej i wołającego, z krokami QSO (CQ, wywołanie, wymiana) i znakiem pewności przy każdym polu. Niżej [Radar](#radar-zawodów-i-smart-sp). |
| **DX** | Karta **DX**: kiedy wołać, gdzie DX mówi, że słucha (`UP 2`), i [gdzie słucha naprawdę](#gdzie-dx-naprawdę-słucha), jego tempo w QSO na godzinę, raport i stacje, z którymi już pracował. |

**Jak użyć**

- **Ragchew.** Każde pole notatki poprawisz ręcznie, a Twoja poprawka nigdy nie jest
  nadpisywana. Karta ma dane jednej stacji, a nie obu stron naraz. **Kopiuj notatkę** kopiuje kartę, **Nowe QSO** zaczyna kolejne; wcześniejsze QSO
  zostają na liście.
- **Contest.** Wybierz zawody w Ustawieniach, karta **Kontekst** (w katalogu są 83: 69 na CW i 14 na
  RTTY) albo format ręczny. Powtórzenia się liczą, więc znak usłyszany kilka razy jest
  bardziej wiarygodny. Kliknij pole, by je skopiować. **Zamień** (klawisz X) zamienia stację
  prowadzącą i wołającego, gdy program pomylił role. W niskim oknie karta ma po jednej linii na stację: znak dłuższy
  niż siedem liter i cyfr kończy się tam wielokropkiem `…`. Cały zobaczysz po najechaniu myszą, a kliknięcie kopiuje go w całości.
- **Gdy znak się zmienia.** Jeden zły odczyt nie zastępuje znaku stacji, która woła CQ. Podobny nowy znak zajmuje jego miejsce po
  swoim drugim nadaniu; do tego czasu stoi małym drukiem.
- **Który numer możesz przepisać.** Ten przy stacji prowadzącej: to jego wpisujesz do logu, gdy ją wołasz. Na prawdziwych
  nagraniach z zawodów był dobry w 87% łączności (z tych, przy których oba znaki na karcie były dobre). **Numeru przy
  wołającym nie przepisuj z karty:** w szybkim ruchu zawodów często stoi tam numer stacji prowadzącej (275 z 359
  pokazanych). Numer wołającego odczytany tylko raz jest pomarańczowy, z `1×` pod spodem na dużej karcie i z małym `?` obok w jednej linii: sprawdź go ze słuchu. Oznaczenie znika, gdy
  ten sam numer przyjdzie w drugim nadaniu.
- **DX.** Wpisz znak DX. Gdy stacja poda swój znak dwa razy w jednym CQ, podpowiada go przycisk (`ZL7DX: Ustaw`) i wystarczy
  jedno kliknięcie. Kontekst faworyzuje wtedy ten znak i typowe zwroty, a znak jest obserwowany jak Twój własny.
  **Wołaj teraz** zapala się, gdy DX skończył nadawać.

**Warto wiedzieć.** Karta DX śledzi własny sygnał stacji DX. Gdzie stacja naprawdę słucha, zobaczysz po włączeniu
**Czytaj wołających**. Notatki Ragchew to pomoc: sprawdzaj je.

## Nauka: ćwicz czytanie CW na żywym paśmie

**Co daje.** Tym Modern CW Decoder się wyróżnia. **Nauka działa na prawdziwych stacjach, które
nadają w tej chwili**, a nie na wygenerowanym tekście: prawdziwy szum, prawdziwe QSB, prawdziwe
„fisty”. Słuchasz i próbujesz czytać ze słuchu. Dekoder jest kluczem odpowiedzi: jego tekst
pojawia się dopiero po ustawionym opóźnieniu (domyślnie jedno słowo), więc zawsze wiesz, czy
przeczytałeś dobrze. Niczego nie wpisujesz i Twoje wyniki nie są zapisywane. Potrzebne jest
wejście na żywo (karta dźwiękowa); pliki nie mają odsłuchu.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-learn-light.png" alt="Obszar Nauka w programie: opóźnienie odsłaniania, pomoce, rząd powtórek z prędkością i Farnsworthem oraz pasek kropek i kresek"></td>
    <td width="50%"><img src="../assets/screenshots/web-learn-light.png" alt="Obszar Nauka w wersji w przeglądarce: pod tekstem rząd powtórek i prędkości, obok karta Dźwięk z ustawieniem Farnswortha"></td>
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
    <td width="50%"><img src="../assets/screenshots/web-quiz-light.png" alt="Quiz w obszarze Nauka: jaki znak był w wymianie, która się właśnie skończyła, i odpowiedzi do wyboru"></td>
  </tr>
  <tr>
    <td align="center"><b>Ręka operatora</b> pod tekstem</td>
    <td align="center"><b>Quiz</b> po wymianie</td>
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
   stacji. Obok światła słowo mówi dlaczego: w zasięgu, za szybka, za słaba albo za szybka i słaba.
   Wybierz poziom **Początkujący** (10), **Średni** (18) lub **Zaawansowany** (28 WPM)
   albo ustaw własne limity. W szerokim oknie karta Stacje i pomoce stoją w kolumnie obok tekstu.
8. Pomoce, każda na osobnym chipie: **kropki i kreski**, objaśnienia skrótów,
   kodów Q i prosignów po najechaniu, skąd nadaje stacja, powtórki, ślad tempa i siły oraz uwaga
   **Ręka operatora** (równa albo ręczna, z regularności kropek; nie mówi, jakiego klucza użyto).
   Ślad ma oś czasu (`−20 s`), a kliknięcie w niego odtwarza od tego miejsca.
9. **Quiz** (domyślnie wyłączony): po zakończonej wymianie pyta o znak wywoławczy i daje trzy albo cztery
   odpowiedzi do wyboru (klawisze `1` do `4`); pytanie leży na dolnej krawędzi tekstu, więc najnowszy wiersz
   zostaje widoczny.

**Warto wiedzieć.** Klucz odpowiedzi to odczyt dekodera i bywa błędny, także tam, gdzie nie ma
`?`; przy słabym sygnale i dużej szybkości traktuj go jako wskazówkę. Progi świateł zmierzono na
sygnałach syntetycznych, nie na prawdziwym paśmie. Opóźnień odsłuchu na żywo, brzmienia zwolnienia
i złączeń pętli nie sprawdzono na prawdziwym sprzęcie ani w Windows. W wersji w przeglądarce nie da
się odsłuchiwać odbiornika SDR przez most (program to potrafi).

## Następne stacje

**Co daje.** Kogo teraz zawołać? W obszarze Contest karta podpowiada do trzech stacji, najlepszą na początku. Przy każdej widać
znak, częstotliwość, siłę sygnału i to, co stacja właśnie robi. Gdy radio jest połączone z komputerem, jeden klawisz
przestawia je na tę stację, a drugi wraca na poprzednie miejsce.

<p align="center"><img src="../assets/screenshots/app-next-stations-light.png" alt="Karta Następne stacje w obszarze Contest: trzy stacje ze znakiem, częstotliwością, siłą i stanem oraz przyciski Dalej, Przypnij, Pomiń, Słuchaj i Cofnij" width="860"></p>

| Karta pisze | Co to znaczy dla Ciebie |
|---|---|
| **skończyła CQ, czeka** | To jest chwila, żeby wołać. |
| **woła CQ**, **powtarza CQ** | Za chwilę będzie słuchać. Przygotuj się. |
| **chyba kończy łączność** | Domysł z `TU` albo `73`: może zaraz będzie wolna. |
| **w trakcie łączności** | Poczekaj albo weź następną. |
| **nie wiadomo, czy wolna** | Program za mało jeszcze odczytał. |

**Jak użyć**

1. Wybierz obszar **Contest** (Ctrl+2) i tryb **Wiele**. W trybie **Jeden** karta zna tylko stację, której słuchasz.
2. Propozycje mają oznaczenia `[1]` do `[3]`, a przypięta stacja `[P]`. To samo oznaczenie stoi na liście Radaru i przy
   podpisie stacji na waterfallu.
3. Używaj klawiszy albo przycisków: `N` dalej, `F` przypnij lub odepnij, `K` pomiń do jej następnego CQ, `H` słuchaj (przestawia
   na tę stację ton programu, a nie radio), `B` cofnij.
4. Pominięta stacja czeka w wierszu **Odłożone**. Kliknięcie jej znaku od razu ją przywraca.

**Z radiem** (program na komputer)

1. W Ustawieniach, karta **Radio**, wybierz, skąd ma przychodzić częstotliwość (Hamlib, flrig albo N1MM), i zaznacz **Kliknięcie może
   stroić radio**.
2. Naciśnij **Ctrl+Enter** albo przycisk **Dostrój** ze znakiem stacji: radio staje na tej stacji.
3. Wiersz **Radio:** mówi, kto tam naprawdę jest: **to ona**, znak innej stacji albo **nic nie odczytano**. Jeśli stacja odpowiedziała w tym
   czasie komuś innemu, wiersz podaje jego znak.
4. **Ctrl+R** albo przycisk **↩** wraca radiem tam, gdzie stało przed pierwszym skokiem, na przykład na częstotliwość, na której
   wołasz CQ.

**Warto wiedzieć**

- Radio rusza się tylko po naciśnięciu klawisza albo przycisku. Program nie przestraja go podczas nadawania, na stację, której już nie słychać,
  ani na inne pasmo, i mówi dlaczego.
- Te klawisze działają w oknie tego programu. W N1MM Logger+ ten sam Ctrl+Enter zapisuje łączność.
- Gdy nadajesz kluczem albo PTT podłączonym do radia, a częstotliwość przychodzi z N1MM, program nie wie, że nadajesz, i może przestroić radio.
- Stacje, które masz już w logu na tym paśmie, mają oznaczenie **B4** i nie trafiają do propozycji ([Dane z N1MM](#dane-z-n1mm-logger)).
- Z [SDR w tle](#sdr-w-tle) karta obejmuje całe pasmo, a nie tylko to, co słychać w radiu.
- Wersja w przeglądarce też ma tę kartę, ale nie przestraja z niej radia.

## Radar zawodów i Smart S&P

**Co daje.** W obszarze Contest **Radar** pokazuje stacje w odbieranym
wycinku jako pinezki na osi częstotliwości. Wybrana stacja ma kartę szczegółów: znak (`?`, gdy
niepewny), tempo (CW) albo bod i odstęp (RTTY), poziom, świeżość ostatniego odczytu i **fazę**
ostatniego nadania: CQ, wymiana, prośba o powtórzenie (`AGN`, `?`, `QRZ?`) albo prawdopodobny
koniec (`TU`, `73`, `SK`). Pod nią jest lista wszystkich stacji, po jednej linii. **Smart S&P**
ocenia stacje do szukania i wołania, a według tej oceny układa się karta [Następne stacje](#następne-stacje).
Kolor grupy (**możliwe okno**, **przygotuj się**, **obserwuj**) zawsze idzie z kształtem ● ◐ ○.

<p align="center"><img src="../assets/screenshots/web-radar-light.png" alt="Radar zawodów: stacje na swoich częstotliwościach, oznaczenia następnych stacji i karta pierwszej z nich z fazą, tempem i siłą sygnału" width="860"></p>

**Jak użyć**

1. Wybierz obszar **Contest** (Ctrl+2). Radar wypełnia się, gdy program słyszy kolejne stacje (do 40,
   od najniższej częstotliwości).
2. Kliknij pinezkę albo linię listy, by zobaczyć szczegóły stacji.
3. Otwórz **Ustawienia punktacji** (domyślnie zwinięte), by ustawić własne tempo (10, 18, 28 WPM albo
   swoją wartość) i strategię: **łatwa łączność**, **szybka łączność** lub **mała konkurencja**.
   Każda stacja dostaje grupę (możliwe okno: tuż po jej CQ, z liczbą sekund; przygotuj się;
   obserwuj) i powody, a propozycje idą za oceną. Samej liczby punktów program nie pokazuje.
4. **Prognoza końca** (eksperyment, tylko CW) jest domyślnie wyłączona. Gdy ją włączysz, przy stacji,
   która powtórzyła ten sam cykl co najmniej trzy razy, zobaczysz, za ile mniej więcej sekund skończy
   łączność.

**Warto wiedzieć.** Każda faza jest opisana jako fakt (odczytany ze słów, pełna ramka) albo
przypuszczenie (kursywa, ramka przerywana). Kolejność mówi, co wolisz przy wybranej
strategii, **a nie jaka jest szansa na łączność**. Obszar DX nie ma Radaru.

### Regulamin zawodów

Dekoder CW może zmienić Twoją kategorię, dekodowanie wielu sygnałów naraz liczy się w niektórych zawodach
jako dekoder wielokanałowy, a kilka zawodów w ogóle zabrania dekoderów.

W katalogu programu są 83 zawody. Dla 22 z 69 zawodów na CW program pokazuje, co regulamin mówi o dekoderach, z datą
sprawdzenia. Przy pozostałych zawodach na CW i w RTTY prosi, żebyś sprawdził to sam. W czterech zawodach dekodery są zakazane i
program każe odbierać ze słuchu: Samuel Morse Memorial Contest, AGCW QRP Contest, AGCW QRP/QRP Party i EUCW QRS
Activity Week. Regulaminy się zmieniają: aktualny zawsze przeczytaj sam.

## Miejsce na CQ

**Co daje.** Zanim zawołasz CQ, szukasz cichego miejsca. Naciśnij `Q`, a program powie, od jak dawna jest cicho tam, gdzie
stoi Twoje radio. Z odbiornikiem [SDR](#sdr) program na komputer pilnuje całego segmentu CW i wypisuje do trzech cichych
miejsc, każde co najmniej 400 Hz od każdego sygnału, który słyszy.

<p align="center"><img src="../assets/screenshots/app-cq-place-light.png" alt="Miejsce na CQ: trzy ciche miejsca z częstotliwością, czasem ciszy i najbliższym sygnałem" width="860"></p>

**Jak użyć**

1. Uruchom odbiór na żywo i naciśnij `Q` w obszarze Ragchew, Contest albo DX.
2. Daj programowi dwie minuty. Krótsze słuchanie nie odróżni cichego miejsca od stacji, która właśnie słucha.
3. Wybierz miejsce klawiszami **↑** i **↓** i naciśnij **Enter**: radio tam staje. **Ctrl+R** wraca, Esc zamyka kartę.
   (Radio musi być połączone, a **Kliknięcie może stroić radio** zaznaczone.)
4. **Posłuchaj i zapytaj QRL?, zanim zawołasz.**

**Warto wiedzieć**

- „Cisza” znaczy, że u Ciebie nic nie słychać. Program nigdy nie mówi, że częstotliwość jest wolna.
- W tłoku zawodów często nie ma żadnego cichego miejsca. Karta wtedy to pisze, a lista pojawia się sama, gdy gdzieś ucichnie.
- Bez SDR, a także w wersji w przeglądarce, widzisz tylko miejsce, w którym stoi radio. Wąski filtr radia ukrywa
  sąsiadów: poszerz go na chwilę.
- Potrzebny jest dźwięk na żywo. Z nagrania nie da się poznać, czy miejsce jest ciche teraz.

## Gdzie DX naprawdę słucha

**Co daje.** DX nadaje `UP`, a na kilku kilohercach wołają setki stacji. Gdzie on słucha? Z włączonym **Czytaj wołających**
program czyta także ich. Znajduje tego, któremu DX właśnie odpowiedział, i pokazuje, gdzie on wołał. Po kilku łącznościach
widzisz, jak DX pracuje: `+0,9 kHz`, idzie w górę.

<p align="center"><img src="../assets/screenshots/app-callers-light.png" alt="Karta DX z odczytem wołających: zmierzone miejsce, w którym DX słucha, ile odpowiedzi udało się umiejscowić i dokąd DX idzie, oraz trójkąty na waterfallu" width="860"></p>

**Jak użyć**

1. Wybierz obszar **DX** (Ctrl+3) i tryb **Jeden**. Nastrój się na własny sygnał stacji DX i wpisz jej znak.
2. Otwórz szeroko filtr odbiornika (około 2,5 kHz), żeby słyszeć naraz DX-a i wołających. Ustaw wolne AGC albo je
   wyłącz; przy szybkim AGC najgłośniejszy wołający zasłania innych.
3. Zaznacz **Czytaj wołających** na karcie DX. Ten sam przełącznik jest w Ustawieniach, karta **Dekoder**.
4. Czytaj kartę: zmierzona odległość od DX-a, ile z jego ostatnich czterech odpowiedzi udało się umiejscowić (**odczytane: 3 z 4**)
   i dokąd idzie (**idzie w górę**, **idzie w dół**, **stoi w miejscu**). Te miejsca zaznaczają trójkąty na waterfallu; najnowszy jest
   najjaśniejszy. Na liście obsłużonych przy każdej stacji stoi, jak daleko od DX-a wołała.

**Warto wiedzieć**

- Odczyt wołających jest domyślnie wyłączony, bo bardziej obciąża procesor: do około 10% jednego rdzenia w programie i około 20% w
  przeglądarce.
- Czyta do 32 wołających, tylko w trybie **Jeden**, na CW, z dekoderem neuronowym i tylko to, co przepuszcza Twój odbiornik.
  Split 5 kHz jest poza jego zasięgiem.
- Miejsca są podane z dokładnością do około 100 Hz. W symulowanych pile-upach, przy 32 czytanych wołających, dobre miejsce dostało 86%
  odpowiedzi, a z 826 pokazanych miejsc jedno było złe. Przy pozostałych karta mówi **nie wiem**. Na prawdziwym pile-upie jeszcze tego nie zmierzono.

## Powtórka z DX-a

**Co daje.** Masz nowy kraj! Naciśnij `V`, a ta chwila wraca jako krótki film: prawdziwy dźwięk, waterfall i litery,
które pojawiają się tak, jak były odczytane. Miło go zachować i miło pokazać znajomym.

<p align="center"><img src="../assets/screenshots/web-replay-light.png" alt="Powtórka z DX-a: film z waterfallem i literami, dwa znaki, które można poprawić, oraz przyciski odtwarzania i zapisu" width="760"></p>

**Jak użyć**

1. Ustaw swój znak w Ustawieniach, karta **Mój znak i alarm**. Bez niego program nie wie, która łączność była Twoja.
2. Po łączności naciśnij `V` albo **Powtórka** na pasku alarmu, na liście **Alarmy** lub na karcie DX.
3. Wybierz łączność. Ostatnie 10 zostaje na liście, dopóki nie zamkniesz programu.
4. W wersji w przeglądarce film gra na stronie. W razie potrzeby popraw znaki, a potem naciśnij **Zapisz film** albo, jeśli Twój system to
   ma, **Udostępnij**. W programie na komputer naciśnij **Otwórz film w przeglądarce**: program zapisze plik w folderze nagrań, a film
   otworzy się w Twojej przeglądarce, z tymi samymi przyciskami.

**Warto wiedzieć**

- **Film powstaje na Twoim komputerze i program nigdzie go nie wysyła.** Jest w nim dźwięk i znak drugiej stacji, więc pomyśl o
  niej, zanim go opublikujesz.
- Film jest pionowy, jak w telefonie (1080 x 1920), i trwa od 12 do 30 sekund. Przeglądarka zapisuje go jako MP4 albo WebM; zapis
  trwa tyle co film, a karta przeglądarki musi być w tym czasie widoczna.
- **Odtwórz** gra na domyślnym wyjściu przeglądarki. Jeśli to karta dźwiękowa radia, film może pójść w eter: wybierz wcześniej inne
  wyjście.
- Program musi odczytać w łączności Twój znak albo coś, co różni się od niego jedną literą lub cyfrą; sam fragment (`SP9?`) nie
  wystarczy. Dźwięk trzyma tylko z ostatnich 5 minut. W RTTY powtórki nie ma.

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

1. Naciśnij `Z` albo kliknij waterfall prawym przyciskiem. Pojawi się prostokąt:
   domyślnie ostatnie 6 sekund i około 150 Hz po obu stronach strojenia.
2. Przeciągnij po waterfallu, żeby zaznaczyć inny fragment, albo przesuwaj prostokąt strzałkami i
   zmieniaj jego rozmiar Shiftem ze strzałkami.
3. Enter odczytuje ponownie, Spacja odsłuchuje, `S` zmienia prędkość, Esc zamyka.
4. Drugi odczyt pojawia się obok oryginału z zaznaczonymi różniącymi się słowami.

**Warto wiedzieć.** Wymaga dźwięku na żywo z karty dźwiękowej, a w programie także z SDR w trybie Odbiornik (program trzyma ostatnie 5 minut). Drugi odczyt jest
robiony na surowym wycinku, bez filtra, i nigdy nie trafia do głównego tekstu, kart ani Radaru.

## Zawody RTTY

**Co daje.** RTTY ma te same pomoce co CW wszędzie tam, gdzie mają sens: listę znaków z oznaczeniami
SCP (**√** i **≈**), kartę wymiany, alarm własnego znaku i Radar z fazą każdego nadania. Dla
**CQ WW RTTY** karta wymiany ma czwartą kolumnę z drugim polem (stan lub prowincja), czytanym po
strefie w obu kolejnościach.

<p align="center"><img src="../assets/screenshots/web-rtty-light.png" alt="RTTY w obszarze Contest wersji w przeglądarce: ton mark i space na waterfallu, tekst nadań, następna stacja i karta wymiany z obiema stacjami" width="860"></p>

**Jak użyć**

1. Naciśnij Ctrl+Y albo przycisk **RTTY** na górnym pasku. Waterfall pokazuje ton mark i space.
2. Kliknij waterfall, by ustawić ton mark. Odstęp, szybkość i polaryzację (odwrócone mark i
   space) ustawisz w Ustawieniach, karta **Dekoder**.
3. W obszarze Contest wybierz swoje zawody w Ustawieniach, karta **Kontekst**. Lista pokazuje zawody trybu, który odbierasz: na RTTY
   jest ich 14, między innymi ARRL RTTY Roundup, CQ World Wide DX (RTTY) i CQ WW WPX (RTTY). Bez wybranych zawodów karta przyjmuje
   każdą wymianę.
4. Jeśli chcesz, wypróbuj **Popraw tekst po końcu nadania (na próbę)** w Ustawieniach, karta **Dekoder**. Program czyta wtedy zakończone nadanie
   jeszcze raz i poprawia je, znając język, znaki wywoławcze i wymianę. Zmienione litery i cyfry są podkreślone.

**Warto wiedzieć.** Dekoder RTTY to klasyczny demodulator, nie sieć neuronowa. Sam śledzi poziom każdego z dwóch tonów, więc czyta lepiej, gdy
jeden z nich zanika. Poprawianie po nadaniu jest na próbę i domyślnie wyłączone: w symulowanych zawodach udział odczytanych wymian wzrósł z
39% do 54%, ale na paśmie tego nie zmierzono. Lista znaków, karty i alarmy zostają przy pierwszym odczycie, a znak spoza bazy może zamienić się w podobny z bazy.
Pasek stanu pokazuje szybkość, odstęp, polaryzację (`NOR` lub `REV`) i ton mark. Regulaminy z katalogu przeczytano tylko pod kątem dekoderów CW: sprawdź, co Twoje
zawody mówią o RTTY.

## Pliki i nagrywanie

**Co daje.** Zdekodujesz nagranie tak, jakby szło na żywo, zajrzysz do szerokopasmowego pliku IQ i
nagrasz własny materiał.

<p align="center"><img src="../assets/screenshots/web-iq-light.png" alt="Nagranie IQ w wersji w przeglądarce: szeroki waterfall w kilohercach RF, prostokąt wybrany Shift i przeciągnięciem oraz przycisk Dekoduj zaznaczenie" width="860"></p>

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
4. W Ustawieniach, karta **Sesja**, jest dziennik sesji (tekst, godziny UTC, oznaczenia, alarmy; program na komputer pisze go
   od początku) i archiwum dźwięku sesji, które włączasz sam. Stare dni mogą być usuwane automatycznie. Strona sama
   niczego nie zapisuje na dysku: dziennik pobierasz ręcznie. Mieści do 60 MB, według naszych obliczeń ok. sześciu godzin pełnego pasma w zawodach.
5. Do zgłoszenia problemu: Ctrl+B oznacza ostatnie 15 sekund, **Nagraj** zachowuje dźwięk.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/web-record-light.png" alt="Górny pasek podczas nagrywania: czerwony przycisk Zapisz WAV z czasem nagrania"></td>
    <td width="50%"><img src="../assets/screenshots/web-settings-session-light.png" alt="Ustawienia, karta Sesja w przeglądarce: przycisk, który pobiera dziennik sesji"></td>
  </tr>
  <tr>
    <td align="center"><b>Nagrywanie w przeglądarce</b>: czerwony przycisk z czasem</td>
    <td align="center"><b>Dziennik sesji</b>: Ustawienia, karta Sesja</td>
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
3. Wybierz **Jeden** i naciśnij **Start**. W wersji w przeglądarce sprawdzisz wcześniej połączenie przyciskiem **Wyślij test**.

Pełne kroki i rozwiązywanie problemów (po angielsku): [N1MM Logger+](n1mm.md).

<p align="center"><img src="../assets/screenshots/web-settings-n1mm-light.png" alt="Ustawienia, karta N1MM w wersji w przeglądarce: przyciski do połączenia z portem TNC i wysłania próby oraz uwaga, że N1MM dostaje pierwszy odczyt" width="760"></p>

**Warto wiedzieć.** Tędy dekoder tylko wysyła tekst: jedna linia na nadanie, zawsze pierwszy odczyt, bo poprawki
przychodzą później. Nie kluczuje radia. Potwierdzono, że N1MM pokazuje tak wysłany tekst;
długiej sesji na żywo razem z N1MM jeszcze nie zrobiono.

### Dane z N1MM Logger+

**Co daje** (program na komputer). N1MM może powiedzieć dekoderowi, co już wie, więc nie ustawiasz tego dwa razy:

- **częstotliwość radia**: waterfall dostaje prawdziwe kiloherce bez drugiego połączenia z radiem;
- **kiedy N1MM nadaje**: program nie bierze Twojego nadawania za obcą stację;
- **Twój znak i zawody**;
- **stacje z logu**: na pasmach, na których masz je zrobione, dostają oznaczenie **B4**, a [Następne stacje](#następne-stacje) je pomijają;
- **koniec łączności**: karta wymiany zamyka się, gdy zapiszesz łączność. Jeśli w logu jest pierwszy odczyt, a [druga opinia](#druga-opinia), przed
  zapisaniem albo po nim, czyta inny znany znak, różny o jedną lub dwie litery, nagłówek karty mówi o tym przez minutę (`✓ G4XYA ≠ G4XYZ?`), żebyś
  zdążył poprawić log.

<p align="center"><img src="../assets/screenshots/app-settings-n1mm-light.png" alt="Ustawienia, karta N1MM w programie na komputer: port TNC i dane z N1MM z przełącznikami" width="760"></p>

**Jak użyć**

1. W N1MM otwórz Config, Config Ports, **Broadcast Data**. Zaznacz **Radio** i **Contacts** i dopisz adres `127.0.0.1:12060`. Adresy, które już tam
   są, zostaw.
2. W dekoderze otwórz Ustawienia, karta **N1MM**, i zaznacz **Odbieraj dane z N1MM (UDP)**. Wiersz niżej pokazuje, że pakiety przychodzą.
3. Pod spodem zdecyduj, czy N1MM może ustawiać Twój znak i zawody i czy karta wymiany ma się zamykać po zapisaniu łączności.
4. Naciśnij **Bierz częstotliwość z N1MM**, jeśli to N1MM ma podawać częstotliwość radia.

**Warto wiedzieć**

- Odbiór danych jest domyślnie wyłączony i wszystko zostaje na Twoim komputerze. Dekoder wysyła do N1MM tylko przestrojenie radia, i tylko po Twoim
  poleceniu. Niczego nie zapisuje w logu i niczego nie nadaje.
- N1MM mówi tylko o tym, co samo nadaje. Klucza ani PTT podłączonego do radia nie widzi.
- Zawody N1MM podaje przy pierwszej zapisanej łączności. Program zna dziewięć tych nazw (na CW: CQ WW, CQ WPX, ARRL DX, IARU, SP DX i All Asian DX; na RTTY: CQ WW,
  CQ WPX i ARRL Roundup); w innych zawodach wybierz je ręcznie.
- Sprawdzono to na nagranych i symulowanych komunikatach, ale jeszcze nie obok działającego N1MM. Jeśli spróbujesz,
  [napisz nam, jak poszło](https://github.com/SP9EPS/modern-cw-decoder/issues).

### Sprawdzenie logu po zawodach

**Co daje.** Jedna zła litera w znaku kosztuje łączność, a sam jej nie zauważysz. Po zawodach jedno polecenie porównuje znaki z Twojego
logu z tymi, które odczytał dekoder, i wypisuje wpisy, którym warto przyjrzeć się drugi raz.

**Jak użyć**

1. W czasie zawodów zostaw włączony dziennik sesji (Ustawienia, karta **Sesja**) i odbieraj dane z N1MM (wyżej).
2. Potem otwórz wiersz poleceń w folderze programu i wpisz:

   ```
   cw-cli log-check "%USERPROFILE%\Documents\ModernCwDecoder\sessions"
   ```

   Z opcją `--all` wypisze też łączności, w których znaku nie odczytał.
3. Obejrzyj każdy wskazany wpis i zdecyduj sam.

**Warto wiedzieć.** Polecenie nigdy nie zmienia logu. Podważa wpis tylko wtedy, gdy w czasie tej łączności dobrze odczytało znak z jedną pomyłką (inna litera, o jedną
za dużo lub za mało albo dwie zamienione miejscami). W symulowanych łącznościach nie podważyło żadnego ze 100 poprawnych wpisów i znalazło wszystkie 100 wpisów z pomyłką,
przy sygnałach silnych i przy słabych (−6 dB w paśmie 2500 Hz). Przy bardzo słabych (−10 dB) podważyło 2 poprawne wpisy i znalazło 65 pomyłek. Po prawdziwych zawodach
jeszcze tego nie sprawdzono.

## Spoty dla loggera i synchronizacja z radiem

**Co daje.** Dwie pomoce na stanowisko, obie domyślnie wyłączone i obie lokalne dla Twojego
komputera. **Synchronizacja z radiem** czyta częstotliwość radia (przez Hamlib `rigctld`, `flrig` albo N1MM),
więc oś waterfalla pokazuje prawdziwe kiloherce, a program wie, kiedy nadajesz. **Spoty** podają
Twojemu loggerowi znaki odczytane przez dekoder przez mały lokalny serwer telnet, jak klaster DX.

**Jak użyć**

1. Ustawienia, karta **Radio**: wybierz **Źródło częstotliwości radia**: **Wyłączone**, **Wpisana ręcznie**, **Hamlib (rigctld)**,
   **flrig** albo **N1MM** (w wersji w przeglądarce: wyłączone, wpisana ręcznie albo most do radia). Jeśli chcesz, zaznacz **Kliknięcie
   może stroić radio**: wtedy radio stroi menu prawego przycisku na waterfallu, a w programie na komputer także Ctrl+Enter
   ([Następne stacje](#następne-stacje)) i Enter ([Miejsce na CQ](#miejsce-na-cq)).
2. Dla spotów, w tej samej karcie włącz **Podawaj spoty loggerowi na tym komputerze** i wpisz swój
   znak. W loggerze dodaj połączenie klastra DX (Telnet) z `127.0.0.1` i portem pokazanym w karcie
   (domyślnie 7300).
3. Wersja w przeglądarce potrzebuje do obu małego programu pomocniczego na Twoim komputerze,
   uruchamianego przez `cw-cli bridge`; strona pokazuje gotowe polecenie z przyciskiem
   **Kopiuj polecenie**.

<table>
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-settings-radio-light.png" alt="Ustawienia, karta Radio w programie na komputer: źródło częstotliwości radia, strojenie i SDR w tle"></td>
    <td width="50%"><img src="../assets/screenshots/web-settings-radio-light.png" alt="Ustawienia, karta Radio w wersji w przeglądarce: skąd program bierze częstotliwość radia i spoty dla loggera"></td>
  </tr>
  <tr>
    <td align="center"><b>Program na komputer</b></td>
    <td align="center"><b>Wersja w przeglądarce</b></td>
  </tr>
</table>

**Warto wiedzieć.** Znak trafia do loggera dopiero po dwukrotnym odczytaniu, a przy włączonej
[drugiej opinii](#druga-opinia) tylko z tekstu końcowego. Spot podaje prędkość i siłę stacji. Strona wysyła spoty na czas także wtedy, gdy jej kartę zasłania inna.
Spoty z własnego dekodera mogą zmienić Twoją kategorię w zawodach (Assisted). Dekoder nie nadaje i nie wysyła do
radia niczego poza strojeniem, o które poprosiłeś.

## SDR

**Co daje.** Program potrafi dekodować IQ prosto z odbiornika SDR, w dwóch trybach: **Odbiornik**,
który działa jak odbiornik SSB (ustawiasz częstotliwość jak w radiu i słuchasz jednej stacji), oraz
**Pasmo**, który znajduje każdy sygnał CW w paśmie SDR i dekoduje każdy osobno: do 512 naraz. Sam z siebie używa 32, 128 albo 256 dekoderów, zależnie od liczby rdzeni procesora; ręcznie (Ustawienia, **SDR**) można ustawić do dwóch razy więcej.
Możesz też nagrywać strumień IQ.

**Jak użyć** (program na komputer)

1. Weź paczkę dla Windows z obsługą SDR: ma w środku biblioteki dla RTL-SDR, Airspy, Airspy HF+, SDRplay i RX888. O innych odbiornikach
   i o sterowniku USB, którego Windows może potrzebować, pisze (po angielsku) [Receiving from an SDR](sdr.md).
2. Ustawienia, karta **SDR**: włącz odbiornik SDR, wybierz urządzenie i tryb, ustaw częstotliwość
   w kHz, potem **Start**.
3. By wypróbować bez sprzętu, wybierz odbiornik **Demo**.
4. W trybie **Pasmo** kliknięcie w dowolne miejsce wiersza tabeli włącza odsłuch tego sygnału. Gdy stacja płynie, jej częstotliwość w tabeli idzie za nią (z opóźnieniem do ok. 30 Hz). Spot do loggera jest poprawiany dopiero po większym ruchu albo po 10 minutach. Odsłuch zostaje tam, gdzie było kliknięcie; gdy ton ucieknie, kliknij wiersz jeszcze raz. Po Stop tabela zostaje na ekranie, oznaczona jako zatrzymana.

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
    <td width="50%"><img src="../assets/screenshots/app-settings-sdr-light.png" alt="Ustawienia, karta SDR w programie: źródło, tryb „Pasmo”, liczba sygnałów dekodowanych naraz, CW albo RTTY, odbiornik, częstotliwość środkowa i wzmocnienie"></td>
    <td width="50%"><img src="../assets/screenshots/app-sdr-light.png" alt="Program z symulowanym odbiornikiem SDR: pasek z częstotliwością, przyciski pasm i Nagraj IQ, a pod nim tekst nastrojonej stacji"></td>
  </tr>
  <tr>
    <td align="center"><b>Ustawienia, karta SDR</b></td>
    <td align="center"><b>Pasek odbiornika</b> nad tekstem</td>
  </tr>
</table>

**Warto wiedzieć.** Dźwięk z programu SDR
przez wirtualny kabel audio działa jak każde inne wejście. Wersja w przeglądarce ma tylko tryb
Odbiornik, przez lokalny most. W trybie **Pasmo** wybierasz, co czytać: **CW** albo **RTTY**.

### SDR w tle

**Co daje** (program na komputer). Ty słuchasz w radiu jednej stacji, a odbiornik SDR obok słucha całego segmentu CW i mówi, co się dzieje
poza Twoim filtrem: kogo zawołać, ze znakiem, częstotliwością i stanem ([Następne stacje](#następne-stacje)), i gdzie jest dość cicho
[na Twoje CQ](#miejsce-na-cq). Jeden klawisz przestawia tam radio.

**Jak użyć**

1. Połącz radio przez Hamlib albo flrig (Ustawienia, karta **Radio**) i zainstaluj sterownik SDR ([Receiving from an SDR](sdr.md), po angielsku).
2. W tej samej karcie zaznacz **SDR słucha całego pasma, gdy dekodujesz dźwięk z radia**. Jeśli program o to poprosi, naciśnij **Odśwież** i wybierz
   odbiornik.
3. Uruchom odbiór dźwięku z radia tak jak zawsze. SDR sam idzie za pasmem radia.
4. W obszarze Contest **Ctrl+Enter** przestraja radio na stację, którą słyszy tylko SDR, a **Ctrl+R** wraca.

**Warto wiedzieć**

- Program przestawia SDR, a radia nigdy. Siła, którą pokazuje przy takiej stacji, dotyczy SDR i jego anteny.
- **≈** przy częstotliwości znaczy, że zegar SDR nie jest jeszcze sprawdzony i może się mylić o kilkaset Hz. Poprawkę daje pierwsza stacja, którą
  słychać i w radiu, i w SDR.
- W zawodach to działa jak skimmer: używaj tego tylko w kategorii Assisted (z pomocą), chyba że regulamin mówi inaczej.
- Gdy SDR przestanie działać, karta to pisze, program co 15 sekund próbuje ponownie, a dekodowanie dźwięku z radia trwa.
- Zajmuje około 15% jednego rdzenia procesora przy 16 stacjach (zmierzono na sygnałach symulowanych). Z prawdziwym odbiornikiem obok prawdziwego
  radia jeszcze tego nie sprawdzono.

## Ustawienia

Otwierasz je Ctrl+, a zamykasz Esc. Ustawienia dla zaawansowanych są na karcie w zwiniętej sekcji **Zaawansowane**.

| Karta | Co w niej jest |
|---|---|
| **Dźwięk** | Urządzenie wejściowe, kanał lewy, prawy lub suma, **Otwórz WAV…**, AFC, wyjście odsłuchu |
| **Dekoder** | Neuronowy (zalecany) lub klasyczny, ile kanałów w trybie **Wiele**, krok strojenia, **Czytaj też wołających**, ustawienia RTTY i poprawianie tekstu RTTY (na próbę) |
| **Kontekst** | **Kontekst**, **Poprawiaj na bieżąco**, **Druga opinia**, **Czekaj dłużej, popraw dokładniej**, zawody i wymiana, baza znaków |
| **Wygląd** | Rozmiar tekstu, motyw, język, waterfall, **Litery na waterfallu**, niepewne litery, Notatnik QSO, lista skrótów |
| **Mój znak i alarm** | Twój znak, alarmy, dźwięk, **Obserwowane znaki** |
| **Sesja** | Dziennik sesji, archiwum dźwięku, instalacja aplikacji z przeglądarki |
| **N1MM** | Port TNC, **Połącz**; w programie na komputer także **Odbieraj dane z N1MM (UDP)** |
| **Radio** | Źródło częstotliwości radia, strojenie kliknięciem, **SDR w tle** (program na komputer), spoty |
| **SDR** | (program na komputer) odbiornik, tryb, częstotliwość, wzmocnienie |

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

Pierwsze uruchomienie pokazuje krótki samouczek w ośmiu krokach (znak, wejście dźwięku ze
sprawdzeniem poziomu, tryby, obszary pracy, niepewne odczyty, waterfall, RTTY, Nauka). Możesz go pominąć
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

## Motywy i spokojny wygląd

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
  <tr>
    <td width="50%"><img src="../assets/screenshots/app-dx-dark.png" alt="Obszar DX w ciemnym motywie"></td>
    <td width="50%"><img src="../assets/screenshots/app-rtty-dark.png" alt="RTTY w ciemnym motywie"></td>
  </tr>
  <tr>
    <td align="center"><b>Ciemny</b>, obszar DX</td>
    <td align="center"><b>Ciemny</b>, RTTY</td>
  </tr>
</table>

**Jak użyć.** Ustawienia, karta **Wygląd**: **Motyw** (na początku ciemny; do wyboru też
jasny, systemowy, wysoki kontrast, nocny), paleta czytelna dla osób z zaburzeniami widzenia barw oraz wyglądy waterfalla opisane
[wyżej](#waterfall-widoki-i-wyglądy).

Pierwszy element paska stanu zawsze mówi, co robi program, jednym słowem i symbolem: zatrzymany,
odbiór, czekam na sygnał (przez 10 sekund nie zdekodowano ani jednej litery), przesterowanie (szczyt powyżej
−1 dBFS w ostatnich 2 sekundach) albo odtwarzanie pliku. Gdy zginął dźwięk, pasek mówi, ile sekund, a gdy
awarię ma sam dekoder, prosi, by nacisnąć Stop i Start.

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
następną stację i to, czy jest wolna. Alarm Twojego znaku też widać na pasku, także ten z drugiej opinii.
Gdy piszesz w loggerze, klawisze nie docierają do dekodera.

## Układ na telefon

Wersja w przeglądarce ma układ dla wąskich okien (do 600 px): większe cele dotykowe (co najmniej
44 na 44 px), ustawienia za przyciskiem z kołem zębatym i pasek stanu zawijany do drugiego rzędu. Najnowszy wiersz tekstu jest
zawsze na ekranie: znaki stoją w jednym rzędzie, który przesuwasz w bok, karty są zwinięte, a przyciski czyszczenia, kopiowania i pobierania
są pod tekstem.

<p align="center"><img src="../assets/screenshots/web-phone-light.png" alt="Wersja w przeglądarce na telefonie: duże przyciski, obszary, waterfall i zdekodowany tekst" width="300"></p>

**Warto wiedzieć.** Zmierzono to w przeglądarce w rozmiarach telefonu; na prawdziwych telefonach
nie testowano, a obsługiwane przeglądarki to nadal Chrome i Edge na komputerze. Program na
komputer nie ma układu na telefon.

## Skróty klawiszowe

Skróty nie działają, gdy piszesz w polu tekstowym. Ta sama lista jest w Ustawieniach, karta **Wygląd**.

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
| Ctrl+T | Pełne okno zawsze na wierzchu (program na komputer) |
| X | Zamień stację prowadzącą i wołającego (Contest) |
| Q | Miejsce na CQ: czy jest cicho tam, gdzie chcesz zawołać CQ |
| V | Powtórka z DX-a: najnowszy film z łączności |
| Strzałki ←/→ | Częstotliwość −/+ 10 Hz |
| Shift+Strzałki ←/→ | −/+ 50 Hz |
| PgUp/PgDn | Częstotliwość SDR +/− 1 kHz (Shift: 10 kHz) |
| End | Na koniec tekstu |
| Ctrl +/−/0 | Rozmiar tekstu |
| + / − | Szybkość waterfalla |
| Ctrl+↑/↓ | Przybliż / oddal waterfall |
| Ctrl+←/→ | Przesuń przybliżony waterfall |
| Shift+↑/↓ | Waterfall o krok wcześniej / później (na żywym obrazie Shift+↑ go zatrzymuje) |
| Ctrl+Home | Waterfall w wybranym zakresie (program, tryb „Pasmo”: całe pasmo) |
| T | Zatrzymaj waterfall i cofnij się w czasie; jeszcze raz: wróć do teraz |
| Z | Magiczne zaznaczenie: zaznacz fragment waterfalla, odsłuchaj i odczytaj ponownie (strzałki przesuwają, Shift+strzałki zmieniają rozmiar, Enter, Spacja, S, Esc) |
| [ / ] | Opóźnienie odsłaniania w Nauce |
| R | Pokaż cały tekst w Nauce |
| , | Powtórz ostatnie sekundy dźwięku w Nauce |
| W | Powtórz od ostatniego słowa w Nauce |
| P | Pauza lub wznowienie dźwięku w Nauce |
| L | Z powrotem na żywo w Nauce |
| O | Pętla ostatniego fragmentu w Nauce (koniec: O, Esc albo L) |
| 1–4 | Odpowiedź w quizie w Nauce (Esc zamyka) |
| Spacja | Pauza lub wznowienie odtwarzanego pliku WAV |
| S | Prędkość powtórki w Nauce (100, 75, 50, 35 %) |
| Ctrl+Enter | Dostrój radio do następnej stacji (Contest, program na komputer) |
| Ctrl+R | Wróć radiem tam, gdzie stało przed Ctrl+Enter (program na komputer) |
| N | Następna propozycja (Contest) |
| F | Przypnij albo odepnij wybraną stację (Contest) |
| K | Pomiń wybraną stację do jej następnego CQ (Contest) |
| H | Słuchaj wybranej stacji (ton programu, bez radia) (Contest) |
| B | Cofnij ostatni wybór na liście (Contest) |
| Plik IQ | Strzałki przesuwają widok, + i − zmieniają skalę czasu, [ i ] skalę pasma, 0 cały plik, Home początek, End znacznik, Spacja odtwarzanie / pauza |

## Prywatność

- Program na komputer **sam nie łączy się z siecią**. Z innymi programami rozmawia tylko przez to, co
  włączysz, i to na Twoim komputerze: port szeregowy i port danych N1MM, łącze z radiem i serwer telnet dla
  loggera. Na inny komputer sięga tylko łącze z radiem, gdy sam wpiszesz tam jego adres.
- Wersja w przeglądarce wczytuje pliki raz; potem działa też bez sieci, z kontekstem i drugą opinią. **Dźwięk i tekst nigdy
  nie opuszczają Twojego komputera**: wszystko jest dekodowane w przeglądarce.
  Publiczna strona anonimowo liczy wejścia i uruchomienia dekodera (PostHog, serwery w UE, bez ciasteczek);
  wyłączysz to w Ustawieniach, na karcie Sesja.
- Nic nie uczy się na Twoich nagraniach. Jeśli chcesz pomóc, wyślij krótkie nagranie ze
  [zgłoszeniem problemu](https://github.com/SP9EPS/modern-cw-decoder/issues).
- Pliki sesji zostają na Twoim dysku i zawierają znaki innych stacji. Film z [powtórki](#powtórka-z-dx-a) też powstaje na Twoim
  komputerze i sam nigdzie nie idzie.

---

[Wróć do README](../README.pl.md) · po angielsku: [How it reads CW](how-it-reads.md) · [Tryby i obszary pracy](modes.md) · [N1MM Logger+](n1mm.md) · [SDR](sdr.md) · [FAQ](faq.md)
