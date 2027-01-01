//! The interface language: a typed message catalogue for English and Polish.
//!
//! Decision (localization plan, task 1): the first slice needs plain labels, one plural rule and no runtime
//! catalogue loading, so messages are a Rust enum with both translations side by side. That keeps key
//! parity a compile-time property (every [`Msg`] arm must name both texts), adds no dependency to the WASM
//! bundle and needs no general-purpose framework. Fluent remains the candidate once messages need
//! translator-editable files or many named arguments; see the plan's ADR note.
//!
//! Only user-interface text is translated. Library metadata, user content and server error bodies are shown
//! as received.

/// A shipped interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Locale {
    #[default]
    En,
    Pl,
}

impl Locale {
    pub const ALL: [Locale; 2] = [Locale::Pl, Locale::En];

    /// The stored and `<html lang>` identifier.
    pub fn id(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Pl => "pl",
        }
    }

    /// A stored identifier; anything else is rejected rather than guessed.
    pub fn parse(id: &str) -> Option<Locale> {
        match id {
            "en" => Some(Locale::En),
            "pl" => Some(Locale::Pl),
            _ => None,
        }
    }

    /// A browser language tag (`pl-PL`, `en_GB`, `PL`): matched by its primary subtag, unsupported -> None.
    pub fn from_tag(tag: &str) -> Option<Locale> {
        let primary = tag.split(['-', '_']).next()?.trim().to_ascii_lowercase();
        Locale::parse(&primary)
    }

    /// The language's own name, shown in the selector in every interface language.
    pub fn native_name(self) -> &'static str {
        match self {
            Locale::En => "English",
            Locale::Pl => "Polski",
        }
    }
}

/// Declares the message keys with both texts side by side, plus the test-only list of every key (so a new
/// key can never be missed by the catalogue tests).
macro_rules! catalogue {
    ($($(#[$doc:meta])* $key:ident => ($en:expr, $pl:expr $(,)?),)+) => {
        /// Message keys, grouped by domain. Never use translated text as an identifier.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Msg {
            $($(#[$doc])* $key,)+
        }

        impl Msg {
            #[cfg(test)]
            pub const ALL: &'static [Msg] = &[$(Msg::$key,)+];

            /// `(English, Polish)`.
            fn texts(self) -> (&'static str, &'static str) {
                match self {
                    $(Msg::$key => ($en, $pl),)+
                }
            }
        }
    };
}

catalogue! {
    // navigation
    NavCollection => ("Collection", "Kolekcja"),
    NavStats => ("Statistics", "Statystyki"),
    StatsPeriod => ("Period", "Okres"),
    StatsDays30 => ("30 days", "30 dni"),
    StatsMonths12 => ("12 months", "12 miesięcy"),
    StatsAllTime => ("All time", "Cały okres"),
    StatsSections => ("Stats sections", "Sekcje statystyk"),
    StatsChapterOverview => ("Overview", "Przegląd"),
    StatsChapterPlayed => ("Most played", "Najczęściej grane"),
    StatsChapterUnplayed => ("Unplayed", "Niegrane"),
    StatsChapterOther => ("Other stats", "Inne statystyki"),
    StatsChapterRhythm => ("By hour", "Według godzin"),
    StatsOpen => ("Open stats", "Otwórz statystyki"),
    DeleteTrackTitle => ("Delete song", "Usuń utwór"),
    DeleteAlbumTitle => ("Delete album", "Usuń album"),
    DeleteArtistTitle => ("Delete artist", "Usuń wykonawcę"),
    DeleteFilesToo => ("Also delete the files from disk", "Usuń również pliki z dysku"),
    DeleteKeepNote => (
        "The files stay on disk and scans skip them. Bring them back under Settings → Library.",
        "Pliki zostają na dysku, a skanowanie je pomija. Przywrócisz je w Ustawienia → Biblioteka.",
    ),
    DeleteFilesWarning => ("The files are deleted for good. This can't be undone.", "Pliki zostaną usunięte na zawsze. Tego nie da się cofnąć."),
    Deleting => ("Deleting", "Usuwanie"),
    DeleteFailed => ("Could not delete. Try again.", "Nie udało się usunąć. Spróbuj ponownie."),
    CachesTitle => ("Caches", "Pamięć podręczna"),
    CachesHint => (
        "Saved answers from MusicBrainz, AcoustID, fanart.tv and the other sources, and converted audio. Everything is fetched or converted again when needed.",
        "Zapisane odpowiedzi z MusicBrainz, AcoustID, fanart.tv i innych źródeł oraz przekonwertowany dźwięk. Wszystko zostanie pobrane lub przekonwertowane ponownie, gdy będzie potrzebne.",
    ),
    CachesClear => ("Clear caches", "Wyczyść pamięć podręczną"),
    WorkersTitle => ("Audio analysis workers", "Wątki analizy dźwięku"),
    RemoteMlTitle => ("Remote machine learning", "Zdalne uczenie maszynowe"),
    RemoteMlHint => (
        "Audio analysis runs on the first of these servers that answers (start one with the \"aether ml\" command, usually on a machine with a GPU). Without one, it runs on this server: on its GPU, else on the processor.",
        "Analiza dźwięku działa na pierwszym z tych serwerów, który odpowiada (uruchom go poleceniem „aether ml”, zwykle na komputerze z GPU). Bez niego działa na tym serwerze: na jego GPU, a bez GPU na procesorze.",
    ),
    RemoteMlUrls => ("Server URLs, one per line, tried in order", "Adresy serwerów, jeden w linii, sprawdzane po kolei"),
    RemoteMlSave => ("Save servers", "Zapisz serwery"),
    RemoteMlKey => ("API key (optional, the same for every server: its AETHER_ML_API_KEY)", "Klucz API (opcjonalny, ten sam dla wszystkich serwerów: ich AETHER_ML_API_KEY)"),
    RemoteMlKeySet => ("A key is saved. Type a new one to replace it.", "Klucz jest zapisany. Wpisz nowy, aby go zastąpić."),
    RemoteMlKeyNone => ("No key: the servers must accept requests without one.", "Brak klucza: serwery muszą przyjmować zapytania bez niego."),
    RemoteMlKeyClear => ("Remove key", "Usuń klucz"),
    RemoteMlSaved => ("Servers saved and checked", "Serwery zapisane i sprawdzone"),
    RemoteMlNone => ("No remote server: analysis runs on this server.", "Brak zdalnego serwera: analiza działa na tym serwerze."),
    RemoteMlUnchecked => ("Not checked yet", "Jeszcze niesprawdzony"),
    RemoteMlUnavailableTitle => ("Machine learning server unavailable", "Serwer uczenia maszynowego niedostępny"),
    WorkersHint => (
        "How many songs are analysed at once. More is faster and uses more processor and memory.",
        "Ile utworów jest analizowanych naraz. Więcej to szybciej, ale większe użycie procesora i pamięci.",
    ),
    WorkersLabel => ("Workers", "Wątki"),
    WorkersAfterRestart => ("Applies after the server restarts.", "Zadziała po ponownym uruchomieniu serwera."),
    WorkersFromEnv => (
        "Set by AETHER_ANALYSIS_WORKERS on the server.",
        "Ustawione na serwerze przez AETHER_ANALYSIS_WORKERS.",
    ),
    UnreadableTitle => ("Files that could not be read", "Pliki, których nie udało się odczytać"),
    UnreadableHint => (
        "Found in the last library scan; they may be damaged or incomplete.",
        "Znalezione przy ostatnim skanowaniu biblioteki; mogą być uszkodzone lub niepełne.",
    ),
    UnreadableNone => ("None", "Brak"),
    UnreadableQueued => ("Reading the file again", "Ponowny odczyt pliku"),
    HiddenTitle => ("Kept on disk, hidden from the library", "Zostawione na dysku, ukryte w bibliotece"),
    HiddenHint => (
        "Songs deleted from the library without their files. Bring one back to read it in the next scan.",
        "Utwory usunięte z biblioteki bez plików. Przywrócony utwór wróci przy najbliższym odczycie.",
    ),
    HiddenNone => ("Nothing hidden", "Nic nie jest ukryte"),
    HiddenBringBack => ("Bring back", "Przywróć"),
    HiddenBrought => ("Coming back with the next read", "Wróci przy najbliższym odczycie"),
    StatsChapterCleanup => ("Play history cleanup", "Porządki w historii"),
    FalseIntro => (
        "Finds plays logged for tracks you skipped, recorded before version 1.10.1",
        "Znajduje odtworzenia zapisane dla pominiętych utworów, sprzed wersji 1.10.1",
    ),
    FalseScan => ("Scan play history", "Przeszukaj historię"),
    FalseScanning => ("Scanning", "Przeszukiwanie"),
    FalseLoadFailed => ("Couldn't load play history", "Nie udało się wczytać historii"),
    FalseActionFailed => ("Failed · nothing changed", "Nie udało się · nic nie zmieniono"),
    FalseSkipped => ("Skipped (removable)", "Pominięte (do usunięcia)"),
    FalseConfirmed => ("Confirmed", "Potwierdzone"),
    FalseUnclear => ("Unclear (kept)", "Niejasne (zostają)"),
    FalseTooShort => ("Track too short to count", "Utwór za krótki, by się liczył"),
    FalseTotal => ("Total plays", "Wszystkie odtworzenia"),
    FalseNothing => ("Nothing to review", "Nie ma nic do przejrzenia"),
    FalseSelectNone => ("Select none", "Odznacz wszystko"),
    FalseBackToResults => ("Back to results", "Wróć do wyników"),
    FalseRestore => ("Restore", "Przywróć"),
    FalseRestored => ("Restored", "Przywrócono"),
    FalseIgnore => ("Ignore", "Ignoruj"),
    FalseWarnRemove => ("Remove deletes the skipped plays and can't be undone", "Usunięcie kasuje pominięte odtworzenia i nie da się go cofnąć"),
    FalseWarnRest => (
        " · ignore keeps all plays and stops flagging the track · music files are never touched",
        " · ignorowanie zostawia wszystkie odtworzenia i przestaje oznaczać utwór · pliki muzyczne nie są ruszane",
    ),
    StatsClockNote => ("Plays by day and hour · local time", "Odtworzenia według dnia i godziny · czas lokalny"),
    StatsClockGrid => ("Plays by day and hour. Arrow keys move, Enter opens an hour", "Odtworzenia według dnia i godziny. Strzałki przesuwają, Enter otwiera godzinę"),
    StatsBusiestHours => ("Busiest hours", "Najbardziej aktywne godziny"),
    StatsNoPlays => ("No plays", "Brak odtworzeń"),
    StatsLoadFailed => ("Couldn't load stats", "Nie udało się wczytać statystyk"),
    StatsNoPlaysYet => ("No plays yet", "Jeszcze nic nie odtworzono"),
    StatsNoPlaysPeriod => ("No plays in this period", "Brak odtworzeń w tym okresie"),
    StatsPlayCounts => ("A play counts after half the track", "Odtworzenie liczy się po połowie utworu"),
    StatsTryLonger => ("Try a longer period", "Wybierz dłuższy okres"),
    StatsReadingPlays => ("Plays", "Odtworzenia"),
    StatsReadingArtists => ("Artists", "Wykonawcy"),
    StatsReadingAlbums => ("Albums", "Albumy"),
    StatsReadingHeard => ("Of library played", "Biblioteki odtworzone"),
    StatsReadingHeardAllTime => ("Of library played · all time", "Biblioteki odtworzone · cały okres"),
    StatsBusiestHour => ("Busiest hour of the week", "Najbardziej aktywna godzina tygodnia"),
    StatsInAlbumOrder => ("Played in album order", "Granych w kolejności albumu"),
    StatsMedianYear => ("Median release year", "Mediana roku wydania"),
    StatsListArtists => ("Artists", "Wykonawcy"),
    StatsListTracks => ("Tracks", "Utwory"),
    StatsTracksPlayed => ("Tracks played", "Odtworzone utwory"),
    StatsAlbumsPlayed => ("Albums played", "Odtworzone albumy"),
    StatsArtistsPlayed => ("Artists played", "Odtworzeni wykonawcy"),
    StatsTracksAnalysed => ("Tracks analysed", "Przeanalizowane utwory"),
    StatsShuffleUnplayed => ("Shuffle 40 unplayed", "Losuj 40 niegranych"),
    StatsAllTimeNote => ("All time", "Cały okres"),
    StatsDecadesKey => ("Size = albums owned · fill = albums played", "Wielkość = posiadane albumy · wypełnienie = odtworzone albumy"),
    StatsSpokenWord => ("Podcasts & audiobooks", "Podcasty i audiobooki"),
    StatsPlaySources => ("Play sources", "Źródła odtworzeń"),
    StatsNoSpoken => ("No podcasts or audiobooks yet", "Jeszcze brak podcastów i audiobooków"),
    StatsSourceLibrary => ("Library", "Biblioteka"),
    StatsSourceSubsonic => ("Subsonic apps", "Aplikacje Subsonic"),
    StatsCouldNotSwitch => ("Couldn't load that period · showing the previous one", "Nie udało się wczytać tego okresu · widać poprzedni"),
    NavRadio => ("Radio", "Radio"),
    NavSearch => ("Search", "Szukaj"),
    NavPlaylists => ("Playlists", "Playlisty"),
    NavPodcasts => ("Podcasts", "Podcasty"),
    NavVibe => ("Vibe", "Klimat"),
    // carousel
    ScrollLeft => ("Scroll left", "Przewiń w lewo"),
    GoToPage => ("Go to page", "Przejdź do strony"),
    ScrollRight => ("Scroll right", "Przewiń w prawo"),
    // home
    GoodMorning => ("Good morning", "Dzień dobry"),
    GoodAfternoon => ("Good afternoon", "Dzień dobry"),
    GoodEvening => ("Good evening", "Dobry wieczór"),
    HomeTagline => ("Your library at a glance", "Twoja biblioteka w skrócie"),
    LibraryRadio => ("Library radio", "Radio z biblioteki"),
    RecentlyAdded => ("Recently added", "Ostatnio dodane"),
    Recommended => ("Recommended", "Polecane"),
    LocalEngine => ("Local engine", "Lokalny silnik"),
    ShowAll => ("Show all", "Pokaż wszystko"),
    PopularPodcasts => ("Popular podcasts", "Popularne podcasty"),
    RadioStations => ("Radio stations", "Stacje radiowe"),
    RadioRowRetry => ("Didn't load. Try again", "Nie wczytano. Spróbuj ponownie"),
    // mood mixer
    MoodMixer => ("Mood mixer", "Mikser nastrojów"),
    PickYourVibe => ("Pick your vibe", "Wybierz klimat"),
    MoodUpbeatHint => ("Bright & uplifting", "Jasny i podnoszący na duchu"),
    MoodEnergeticHint => ("Lively & danceable", "Żywy i taneczny"),
    MoodCalmHint => ("Relaxed & mellow", "Wyluzowany i łagodny"),
    MoodMelancholicHint => ("Wistful & reflective", "Tęskny i refleksyjny"),
    MoodIntenseHint => ("Heavy & powerful", "Ciężki i mocny"),
    MoodsFromAnalysis => ("Moods are based on audio analysis of your library", "Nastroje wynikają z analizy dźwięku Twojej biblioteki"),
    MoodPresetsFailed => ("Failed to load mood presets", "Nie udało się wczytać nastrojów"),
    MoodNotEnough => (
        "Not enough tracks for this mood. Analyse more music or choose a different mood.",
        "Za mało utworów dla tego nastroju. Przeanalizuj więcej muzyki albo wybierz inny nastrój.",
    ),
    MoodMixFailed => ("Failed to generate mix", "Nie udało się utworzyć miksu"),
    MoodMixNotSaved => ("This mix could not be saved", "Nie udało się zapisać tego miksu"),
    MoodMixNoPlayable => ("None of its songs can be played.", "Żadnego z jego utworów nie da się odtworzyć."),
    // header
    Home => ("Home", "Strona główna"),
    SearchPlaceholder => ("What do you want to play?", "Czego chcesz posłuchać?"),
    SearchPlaceholderShort => ("Search...", "Szukaj…"),
    SyncLibrary => ("Sync library", "Synchronizuj bibliotekę"),
    NavHome => ("Home", "Start"),
    NavMore => ("More", "Więcej"),
    CloseMenu => ("Close menu", "Zamknij menu"),
    CreatePlaylist => ("Create playlist", "Utwórz playlistę"),
    ToggleQueuePanel => ("Toggle queue panel", "Pokaż lub ukryj kolejkę"),
    OpenPanel => ("Open panel", "Otwórz panel"),
    // profile menu
    Profiles => ("Profiles", "Profile"),
    ChooseProfile => ("Choose profile", "Wybierz profil"),
    SwitchProfile => ("Switch profile", "Zmień profil"),
    WhoIsListening => ("Who's listening?", "Kto słucha?"),
    ProfilePinAsk => ("Enter the profile PIN", "Wpisz PIN profilu"),
    ProfilePasswordAsk => ("Enter the account password", "Wpisz hasło konta"),
    ProfileUnlock => ("Switch", "Przełącz"),
    ProfilePinTitle => ("Profile PIN", "PIN profilu"),
    ProfilePinHint => ("Needed to switch into this profile from another one, or out of a Kids profile. Without a PIN the account password is asked.", "Wymagany przy przejściu na ten profil z innego oraz przy wyjściu z profilu dziecięcego. Bez PIN-u pytamy o hasło konta."),
    ProfilePinNew => ("New PIN (4 to 8 digits)", "Nowy PIN (od 4 do 8 cyfr)"),
    ProfilePinSave => ("Save PIN", "Zapisz PIN"),
    ProfilePinRemove => ("Remove PIN", "Usuń PIN"),
    ProfilePinSaved => ("PIN saved", "PIN zapisany"),
    ProfilePinRemoved => ("PIN removed", "PIN usunięty"),
    ProfilePinInvalid => ("The PIN must be 4 to 8 digits", "PIN musi mieć od 4 do 8 cyfr"),
    SignOutEverywhere => ("Sign out everywhere", "Wyloguj wszędzie"),
    SignOutEverywhereHint => ("Ends every sign-in of this account, on every device, this one included.", "Kończy wszystkie logowania tego konta na każdym urządzeniu, także na tym."),
    ManageProfiles => ("Manage profiles", "Zarządzaj profilami"),
    SignOut => ("Sign out", "Wyloguj się"),
    // library scan toasts
    ScanStarting => ("Starting scan…", "Rozpoczynam skanowanie…"),
    ScanFinished => ("Scan finished", "Skanowanie zakończone"),
    ScanStillRunning => (
        "Scan is still running; refresh the page later",
        "Skanowanie wciąż trwa; odśwież stronę później",
    ),
    TheMusicDirectory => ("the music directory", "katalog z muzyką"),
    UnknownError => ("unknown error", "nieznany błąd"),
    // sign-in and first run
    Loading => ("Loading…", "Wczytywanie…"),
    WelcomeBack => ("Welcome back", "Witaj ponownie"),
    Username => ("Username", "Nazwa użytkownika"),
    Password => ("Password", "Hasło"),
    UsernamePlaceholder => ("Enter your username", "Wpisz nazwę użytkownika"),
    PasswordPlaceholder => ("Enter your password", "Wpisz hasło"),
    SignIn => ("Sign In", "Zaloguj się"),
    CreateAnAccount => ("Create an account", "Utwórz konto"),
    LoginFieldsRequired => ("Enter a username and a password", "Wpisz nazwę użytkownika i hasło"),
    /// The server's sign-in rejection (401), recognized by status; the body stays as received.
    InvalidCredentials => ("Invalid credentials", "Nieprawidłowa nazwa użytkownika lub hasło"),
    SetupTagline => (
        "Welcome to your personal music streaming platform",
        "Witaj na Twojej osobistej platformie do słuchania muzyki",
    ),
    CreateAdminAccount => ("Create Your Admin Account", "Utwórz konto administratora"),
    ChooseUsername => ("Choose a username", "Wybierz nazwę użytkownika"),
    PasswordLengthHint => ("8 to 256 characters", "Od 8 do 256 znaków"),
    ConfirmPassword => ("Confirm Password", "Potwierdź hasło"),
    ConfirmPasswordPlaceholder => ("Confirm your password", "Wpisz hasło ponownie"),
    Continue => ("Continue", "Dalej"),
    SyncSettingUp => ("Setting things up", "Przygotowywanie"),
    SyncDidNotFinish => ("Sync didn't finish", "Synchronizacja nie została ukończona"),
    SyncScanning => ("Scanning your music library…", "Skanowanie biblioteki muzycznej…"),
    SyncAllSet => ("All set! Opening your library…", "Gotowe! Otwieranie biblioteki…"),
    SyncStartFailed => (
        "Failed to start sync. You can skip and start it later from the scan button.",
        "Nie udało się rozpocząć synchronizacji. Możesz pominąć i uruchomić ją później przyciskiem skanowania.",
    ),
    SyncScanFailed => ("Scan failed. You can skip and try again later.", "Skanowanie nie powiodło się. Możesz pominąć i spróbować później."),
    SyncStepTracks => ("Scanning tracks", "Skanowanie utworów"),
    SyncStepLibrary => ("Building library", "Budowanie biblioteki"),
    SyncStepAlbums => ("Organizing albums", "Porządkowanie albumów"),
    SyncStepIndexes => ("Creating indexes", "Tworzenie indeksów"),
    SyncBackground => (
        "Enrichment and sound analysis go on in the background once you're in.",
        "Wzbogacanie danych i analiza brzmienia będą trwać w tle, gdy już wejdziesz.",
    ),
    MetaEditArtist => ("Edit artist details", "Edytuj dane wykonawcy"),
    MetaEditAlbum => ("Edit album details", "Edytuj dane albumu"),
    MetaArtistName => ("Artist name", "Nazwa wykonawcy"),
    MetaAlbumTitle => ("Album title", "Tytuł albumu"),
    MetaBio => ("Biography", "Biografia"),
    MetaYear => ("Year", "Rok"),
    MetaYearInvalid => ("The year must be a number from 1 to 9999", "Rok musi być liczbą od 1 do 9999"),
    MetaGenresHint => ("Separate genres with commas.", "Gatunki oddziel przecinkami."),
    MetaImageUrl => ("Image URL", "Adres obrazu"),
    MetaCoverUrl => ("Cover URL", "Adres okładki"),
    MetaMbid => ("MusicBrainz ID", "Identyfikator MusicBrainz"),
    MetaRgMbid => ("MusicBrainz release group ID", "Identyfikator grupy wydań MusicBrainz"),
    MetaSave => ("Save changes", "Zapisz zmiany"),
    MetaEdited => ("Edited", "Edytowano"),
    MetaRestore => ("Restore original", "Przywróć oryginał"),
    MetaConfirmRestore => ("Confirm: restore original", "Potwierdź przywrócenie oryginału"),
    MetaSaved => ("Details saved", "Zapisano dane"),
    MetaRestored => ("Original details restored", "Przywrócono oryginalne dane"),
    StepAccount => ("Account", "Konto"),
    StepIntegrations => ("Integrations", "Integracje"),
    IntegrationsTitle => ("Connect your services", "Podłącz swoje usługi"),
    IntegrationsIntro => (
        "Optional. Set up Soulseek now to search for and download music, or do it later in Settings.",
        "Opcjonalnie. Skonfiguruj Soulseek teraz, żeby wyszukiwać i pobierać muzykę, albo zrób to później w Ustawieniach.",
    ),
    SkipForNow => ("Skip for now", "Pomiń na razie"),
    FinishSetup => ("Finish setup", "Zakończ konfigurację"),
    AccountExistsRedirecting => (
        "An account already exists. Redirecting to sign in…",
        "Konto już istnieje. Przekierowuję do logowania…",
    ),
    UsernameLength => (
        "Username must be 3 to 50 characters",
        "Nazwa użytkownika musi mieć od 3 do 50 znaków",
    ),
    PasswordLength => ("Password must be 8 to 256 characters", "Hasło musi mieć od 8 do 256 znaków"),
    PasswordsDoNotMatch => ("Passwords do not match", "Hasła nie są zgodne"),
    // player
    NotPlaying => ("Not Playing", "Nic nie gra"),
    SelectSomethingToPlay => ("Select something to play", "Wybierz coś do odtworzenia"),
    PlaybackControls => ("Playback controls", "Sterowanie odtwarzaniem"),
    Play => ("Play", "Odtwórz"),
    Pause => ("Pause", "Wstrzymaj"),
    Shuffle => ("Shuffle", "Odtwarzanie losowe"),

    Rewind30 => ("Rewind 30 seconds", "Cofnij o 30 sekund"),
    Forward30 => ("Forward 30 seconds", "Przewiń o 30 sekund do przodu"),
    PreviousTrack => ("Previous track", "Poprzedni utwór"),
    NextTrack => ("Next track", "Następny utwór"),
    RepeatOff => ("Repeat off", "Powtarzanie wyłączone"),
    RepeatAll => ("Repeat all", "Powtarzaj wszystko"),
    RepeatOne => ("Repeat one", "Powtarzaj jeden utwór"),
    RepeatOffHint => ("Repeat: off", "Powtarzanie: wyłączone"),
    RepeatAllHint => ("Repeat: all (loop queue)", "Powtarzanie: wszystko (cała kolejka w pętli)"),
    RepeatOneHint => ("Repeat: one (loop this track)", "Powtarzanie: jeden (ten utwór w pętli)"),
    Seek => ("Seek", "Pozycja odtwarzania"),
    SeekHint => ("Click or drag to seek", "Kliknij lub przeciągnij, aby przewinąć"),
    Mute => ("Mute", "Wycisz"),
    Volume => ("Volume", "Głośność"),
    SleepTimer => ("Sleep timer", "Wyłącznik czasowy"),
    SleepTimerOptions => ("Sleep timer options", "Opcje wyłącznika czasowego"),
    CancelTimer => ("Cancel Timer", "Anuluj wyłącznik"),
    AddToQueue => ("Add to queue", "Dodaj do kolejki"),
    NothingToShuffle => ("The library has no tracks to shuffle", "W bibliotece nie ma utworów do odtwarzania losowego"),
    // settings
    SettingsEyebrow => ("System configuration", "Konfiguracja systemu"),
    SettingsTitle => ("Settings", "Ustawienia"),
    SettingsSections => ("Settings sections", "Sekcje ustawień"),
    SectionAccount => ("Account", "Konto"),
    SectionAppearance => ("Appearance & language", "Wygląd i język"),
    Language => ("Language", "Język"),
    LanguageHint => ("Interface language", "Język interfejsu"),
    Theme => ("Theme", "Motyw"),
    ThemeHint => ("Colours of the whole app", "Kolory całej aplikacji"),
    SavedToProfile => (
        "Saved to this profile. Before sign-in, this device's choice is used.",
        "Zapisywane w tym profilu. Przed zalogowaniem obowiązuje wybór tego urządzenia.",
    ),
    AppearanceSaveFailed => (
        "Couldn't save the change to your profile; it was undone.",
        "Nie udało się zapisać zmiany w profilu; została cofnięta.",
    ),
    // settings: account
    SignedInAs => ("Signed in as", "Zalogowano jako"),
    RoleAdministrator => ("Administrator", "Administrator"),
    RoleMember => ("Member", "Użytkownik"),
    ChangePasswordHint => ("Change your account password", "Zmień hasło do konta"),
    Change => ("Change", "Zmień"),
    Cancel => ("Cancel", "Anuluj"),
    CurrentPassword => ("Current password", "Obecne hasło"),
    NewPasswordLabel => ("New password (6+ characters)", "Nowe hasło (co najmniej 6 znaków)"),
    NewPasswordPlaceholder => ("New password (8 to 256 characters)", "Nowe hasło (od 8 do 256 znaków)"),
    ConfirmNewPassword => ("Confirm new password", "Potwierdź nowe hasło"),
    ChangePasswordButton => ("Change Password", "Zmień hasło"),
    PasswordChangeWarning => (
        "Changing your password signs out every app that uses these tokens. You will need to create new ones.",
        "Zmiana hasła wyloguje wszystkie aplikacje, które używają tych tokenów. Trzeba będzie utworzyć nowe.",
    ),
    EnterCurrentPassword => ("Enter your current password", "Wpisz obecne hasło"),
    NewPasswordLength => (
        "New password must be 8 to 256 characters",
        "Nowe hasło musi mieć od 8 do 256 znaków",
    ),
    /// The change-password success (200); the server's body is not shown.
    PasswordChanged => ("Password changed successfully", "Hasło zostało zmienione"),
    Notifications => ("Notifications", "Powiadomienia"),
    NoAlerts => ("No alerts: you're all caught up", "Brak powiadomień: wszystko przeczytane"),
    MarkAsRead => ("Mark as read", "Oznacz jako przeczytane"),
    MarkAllAsRead => ("Mark all as read", "Oznacz wszystkie jako przeczytane"),
    ClearAll => ("Clear all", "Wyczyść wszystkie"),
    NewAlert => ("New: ", "Nowe: "),
    View => ("View", "Pokaż"),
    DownloadComplete => ("Download complete", "Pobieranie zakończone"),
    DownloadFailed => ("Download failed", "Pobieranie nieudane"),
    EnrichmentFailuresTitle => ("Enrichment failures", "Błędy wzbogacania danych"),
    UnreadableSecretHint => ("The stored value could not be decrypted, so it counts as not set. Restore the server's settings key, or enter the value again in Settings.", "Zapisanej wartości nie da się odszyfrować, więc liczy się jako nieustawiona. Przywróć klucz ustawień serwera albo wpisz wartość ponownie w Ustawieniach."),
    TwoFactorTitle => ("Two-factor sign-in", "Logowanie dwuetapowe"),
    TwoFactorOn => ("On: sign-in asks for a code from your authenticator app", "Włączone: logowanie wymaga kodu z aplikacji uwierzytelniającej"),
    TwoFactorOff => ("Off", "Wyłączone"),
    TwoFactorSetUp => ("Set up", "Skonfiguruj"),
    TwoFactorEnable => ("Turn on", "Włącz"),
    TwoFactorTurnOff => ("Turn off", "Wyłącz"),
    TwoFactorNewCodes => ("New recovery codes", "Nowe kody odzyskiwania"),
    TwoFactorScan => ("Scan the QR code with an authenticator app, then type the code it shows.", "Zeskanuj kod QR aplikacją uwierzytelniającą i wpisz pokazany kod."),
    TwoFactorQrAlt => ("QR code for an authenticator app", "Kod QR dla aplikacji uwierzytelniającej"),
    TwoFactorSecretText => ("Or type this key into the app", "Albo wpisz ten klucz w aplikacji"),
    TwoFactorSaveCodes => ("Save these recovery codes now. Each one signs in once if you lose the app. They are not shown again.", "Zapisz teraz te kody odzyskiwania. Każdy pozwala zalogować się raz, gdy stracisz aplikację. Nie zostaną pokazane ponownie."),
    TwoFactorCodesSaved => ("I saved them", "Zapisane"),
    TwoFactorProveHint => ("Type your password and a code from the app (or a recovery code).", "Wpisz hasło i kod z aplikacji (albo kod odzyskiwania)."),
    TwoFactorFieldsRequired => ("Type the password and the code", "Wpisz hasło i kod"),
    TwoFactorTurnedOff => ("Two-factor sign-in is off", "Logowanie dwuetapowe wyłączone"),
    TwoFactorCode => ("Authentication code", "Kod uwierzytelniający"),
    TwoFactorCodeHint => ("The six-digit code from your authenticator app, or a recovery code", "Sześciocyfrowy kod z aplikacji uwierzytelniającej albo kod odzyskiwania"),
    TwoFactorCodeRequired => ("Type the code", "Wpisz kod"),
    InvalidTwoFactorCode => ("Invalid code", "Nieprawidłowy kod"),
    UsersReset2fa => ("Turn off 2FA", "Wyłącz 2FA"),
    UsersReset2faDone => ("Two-factor sign-in turned off for this user", "Logowanie dwuetapowe tego użytkownika wyłączone"),
    ShowAiPodcasts => ("Show AI-generated podcasts", "Pokazuj podcasty generowane przez AI"),
    ShowAiPodcastsHint => (
        "Shows and episodes labelled AI are hidden unless this is on; unlabelled ones always show",
        "Audycje i odcinki oznaczone jako AI są ukryte, dopóki ta opcja jest wyłączona; nieoznaczone są zawsze widoczne",
    ),
    // settings: profiles
    ProfilesIntro => (
        "Up to 5 profiles, including main. Multiple kids profiles are allowed. Kids has no content filters yet. No PIN is required: profiles are not a security boundary.",
        "Do 5 profili, wliczając główny. Można mieć kilka profili dziecięcych. Profil dziecięcy nie ma jeszcze filtrów treści. PIN nie jest wymagany: profile nie są zabezpieczeniem.",
    ),
    ProfileLimitReached => (
        "Profile limit reached. Delete a profile before adding another.",
        "Osiągnięto limit profili. Usuń jeden z profili, zanim dodasz kolejny.",
    ),
    OnlyMainManagesProfiles => (
        "Only the main profile can manage profiles.",
        "Tylko profil główny może zarządzać profilami.",
    ),
    EditProfile => ("Edit profile", "Edytuj profil"),
    AddProfile => ("Add profile", "Dodaj profil"),
    KindMain => ("Main", "Główny"),
    KindKids => ("Kids", "Dziecięcy"),
    KindStandard => ("Standard", "Standardowy"),
    KindUnknown => ("Unknown", "Nieznany"),
    MainKindFixed => ("Main profile kind cannot be changed.", "Rodzaju profilu głównego nie można zmienić."),
    ProfileKindGroup => ("Profile kind", "Rodzaj profilu"),
    AvatarPreset => ("Avatar preset", "Awatar"),
    AvatarInitial => ("Initial", "Inicjał"),
    AvatarCat => ("Cat", "Kot"),
    AvatarDog => ("Dog", "Pies"),
    AvatarFox => ("Fox", "Lis"),
    AvatarOwl => ("Owl", "Sowa"),
    AvatarBear => ("Bear", "Niedźwiedź"),
    AvatarPanda => ("Panda", "Panda"),
    AvatarRabbit => ("Rabbit", "Królik"),
    AvatarPenguin => ("Penguin", "Pingwin"),
    AvatarRobot => ("Robot", "Robot"),
    AvatarRocket => ("Rocket", "Rakieta"),
    AvatarStar => ("Star", "Gwiazda"),
    AvatarMusic => ("Music", "Muzyka"),
    ProfileName => ("Profile name", "Nazwa profilu"),
    ProfileNamePlaceholder => ("Profile name (1–50 characters)", "Nazwa profilu (1–50 znaków)"),
    SaveProfile => ("Save profile", "Zapisz profil"),
    ProfileSaved => ("Profile saved", "Profil zapisany"),
    KidsAllowedMusic => ("Allowed music", "Dozwolona muzyka"),
    KidsAllowedNone => (
        "Nothing approved: the whole library except explicit music. Approve artists, albums or playlists on their pages to allow only them.",
        "Nic nie zatwierdzono: cała biblioteka bez muzyki explicit. Zatwierdź artystów, albumy lub playlisty na ich stronach, aby dopuścić tylko je."
    ),
    KidsAllowedSome => (
        "Only these, and never explicit music. Approve more on artist, album or playlist pages.",
        "Tylko to i nigdy muzyka explicit. Kolejne zatwierdzisz na stronach artystów, albumów i playlist."
    ),
    KidsWithdraw => ("Withdraw", "Cofnij"),
    ProfileDeleted => ("Profile and personal data deleted", "Usunięto profil i jego dane osobiste"),
    DeleteProfilePermanently => ("Delete profile permanently", "Usuń profil na zawsze"),
    DeleteProfileWarning => (
        "This cannot be undone. Deleting this profile permanently deletes its playlists, listening history, stars, ratings, settings, playback state, bookmarks, podcast follows/progress/download records and app tokens. Its sessions and app tokens stop working. Other profiles and the shared library are not deleted.",
        "Tej operacji nie można cofnąć. Usunięcie profilu na zawsze usuwa jego playlisty, historię słuchania, gwiazdki, oceny, ustawienia, stan odtwarzania, zakładki, obserwowane podcasty wraz z postępem i pobraniami oraz tokeny aplikacji. Jego sesje i tokeny aplikacji przestają działać. Inne profile i wspólna biblioteka nie są usuwane.",
    ),
    ConfirmProfileName => ("Confirm profile name", "Potwierdź nazwę profilu"),
    DeletePermanently => ("Delete permanently", "Usuń na zawsze"),
    ProfileNameLength => ("Profile name must be 1 to 50 characters", "Nazwa profilu musi mieć od 1 do 50 znaków"),
    InvalidProfileKind => ("Invalid profile kind", "Nieprawidłowy rodzaj profilu"),
    UnknownAvatar => ("Unknown avatar", "Nieznany awatar"),
    // settings: app tokens
    SectionApps => ("Apps", "Aplikacje"),
    AppsIntro => (
        "Only this profile's Subsonic app tokens are listed. Each profile manages its own tokens, including main. The account shares a limit of 50 tokens across all profiles; the server enforces it.",
        "Widoczne są tylko tokeny aplikacji Subsonic tego profilu. Każdy profil, także główny, zarządza własnymi tokenami. Wszystkie profile konta mają wspólny limit 50 tokenów; pilnuje go serwer.",
    ),
    NoAppTokens => ("No app tokens for this profile.", "Ten profil nie ma tokenów aplikacji."),
    Revoke => ("Revoke", "Unieważnij"),
    AppTokenRevoked => ("App token revoked", "Token aplikacji unieważniony"),
    AppTokenCopied => ("App token copied", "Skopiowano token aplikacji"),
    CopyBlocked => (
        "Copy was blocked. Select and copy the token manually.",
        "Kopiowanie zostało zablokowane. Zaznacz i skopiuj token ręcznie.",
    ),
    SaveTokenNow => (
        "Save this app token now. It is shown only once; dismissing or leaving Settings hides it permanently. Use your account username and this token in your Subsonic app. It signs into this profile.",
        "Zapisz teraz ten token aplikacji. Jest pokazywany tylko raz; po ukryciu go lub wyjściu z Ustawień zniknie na zawsze. W aplikacji Subsonic użyj nazwy użytkownika konta i tego tokenu. Token loguje do tego profilu.",
    ),
    NewAppToken => ("New app token (shown once)", "Nowy token aplikacji (pokazywany raz)"),
    CopyToken => ("Copy token", "Kopiuj token"),
    HideToken => ("I saved it — hide token", "Zapisano — ukryj token"),
    RefreshAppTokens => ("Refresh app tokens", "Odśwież tokeny aplikacji"),
    AppDeviceName => ("App device name", "Nazwa urządzenia aplikacji"),
    DeviceNamePlaceholder => ("Device name (e.g. Phone)", "Nazwa urządzenia (np. Telefon)"),
    CreateAppToken => ("Create app token", "Utwórz token aplikacji"),
    DeviceNameRequired => ("Device name is required", "Podaj nazwę urządzenia"),
    DeviceNameTooLong => (
        "Device name must be at most 100 characters",
        "Nazwa urządzenia może mieć najwyżej 100 znaków",
    ),
    // settings: Soulseek through slskd (admin on the main profile only)
    SectionSoulseek => ("Soulseek (via slskd)", "Soulseek (przez slskd)"),
    SoulseekIntro => (
        "The server's connection to your own slskd instance, used for Soulseek search and downloads. It applies to the whole server; only the administrator's main profile sees it.",
        "Połączenie serwera z Twoją instancją slskd, używane do wyszukiwania i pobierania z Soulseek. Dotyczy całego serwera; widzi je tylko główny profil administratora.",
    ),
    SoulseekEnabled => ("Use slskd", "Używaj slskd"),
    SoulseekEnabledHint => (
        "Off by default. Search and downloads need it on and an address.",
        "Domyślnie wyłączone. Wyszukiwanie i pobieranie wymagają włączenia i adresu.",
    ),
    SlskdAddress => ("slskd address", "Adres slskd"),
    SlskdAddressPlaceholder => ("e.g. http://localhost:5030", "np. http://localhost:5030"),
    SlskdApiKeyLabel => ("slskd API key", "Klucz API slskd"),
    SlskdKeyKeepPlaceholder => (
        "Saved – leave empty to keep it",
        "Zapisany – zostaw puste, aby go zachować",
    ),
    SlskdKeyNewPlaceholder => ("Paste the API key", "Wklej klucz API"),
    SlskdKeySaved => (
        "An API key is saved. It is never shown again.",
        "Klucz API jest zapisany. Nie jest już nigdy pokazywany.",
    ),
    SlskdKeyNotSaved => ("No API key is saved.", "Nie zapisano klucza API."),
    ClearSlskdKey => ("Remove the saved API key", "Usuń zapisany klucz API"),
    SlskdKeyDroppedOnNewAddress => (
        "Saving a different address removes the saved API key unless you enter it again.",
        "Zapisanie innego adresu usuwa zapisany klucz API, chyba że wpiszesz go ponownie.",
    ),
    SaveSoulseek => ("Save slskd settings", "Zapisz ustawienia slskd"),
    TestSlskdConnection => ("Test connection", "Testuj połączenie"),
    SoulseekSaved => ("slskd settings saved", "Zapisano ustawienia slskd"),
    SlskdConnected => ("Connected to slskd", "Połączono ze slskd"),
    SlskdNotConfirmed => (
        "The server did not confirm the connection",
        "Serwer nie potwierdził połączenia",
    ),
    SlskdUrlRequired => ("Enter the slskd address", "Podaj adres slskd"),
    SlskdSaveBeforeTest => (
        "Save the key removal before testing",
        "Przed testem zapisz usunięcie klucza",
    ),
    // settings: Soulseek network status and commands (D-306)
    NetworkHeading => ("Soulseek network", "Sieć Soulseek"),
    NetworkDisconnected => ("Not connected", "Nie połączono"),
    NetworkConnecting => ("Connecting…", "Łączenie…"),
    NetworkConnectedNotSignedIn => (
        "Connected, not signed in yet",
        "Połączono, jeszcze bez zalogowania",
    ),
    NetworkSigningIn => ("Signing in…", "Logowanie…"),
    NetworkSignedIn => ("Connected and signed in", "Połączono i zalogowano"),
    NetworkDisconnecting => ("Disconnecting…", "Rozłączanie…"),
    NetworkUnknownState => ("Unknown state", "Nieznany stan"),
    NetworkRetrying => (
        "slskd keeps retrying the connection until it succeeds or you disconnect.",
        "slskd ponawia połączenie, dopóki się nie uda albo go nie rozłączysz.",
    ),
    NetworkPendingReconnect => (
        "A changed slskd setting takes effect after Disconnect and Connect.",
        "Zmienione ustawienie slskd zadziała po rozłączeniu i ponownym połączeniu.",
    ),
    NetworkNotConfigured => (
        "slskd is not turned on with an address yet. Set it up under Advanced below.",
        "slskd nie jest jeszcze włączony z adresem. Skonfiguruj go niżej w sekcji Zaawansowane.",
    ),
    NetworkKeyRejected => ("slskd rejected the API key", "slskd odrzucił klucz API"),
    NetworkNoAnswer => ("slskd did not answer", "slskd nie odpowiedział"),
    NetworkUnexpected => ("slskd answered unexpectedly", "slskd odpowiedział nieoczekiwanie"),
    NetworkOutboundOff => (
        "Outbound connections are turned off on this server",
        "Połączenia wychodzące są na tym serwerze wyłączone",
    ),
    NetworkAdminKeyRequired => (
        "slskd refused: Connect and Disconnect need an slskd API key with the administrator role.",
        "slskd odmówił: Połącz i Rozłącz wymagają klucza API slskd z rolą administratora.",
    ),
    NetworkConnect => ("Connect", "Połącz"),
    NetworkDisconnect => ("Disconnect", "Rozłącz"),
    NetworkRefresh => ("Test connection", "Testuj połączenie"),
    NetworkTestHelp => ("Checks whether slskd is available; no Soulseek username or password is required. Soulseek login status is shown separately. This does not save the form or connect.", "Sprawdza dostępność slskd; login i hasło Soulseek nie są wymagane. Stan logowania do Soulseek jest pokazany osobno. Test nie zapisuje formularza ani nie łączy z siecią."),
    NetworkEngineAvailable => ("slskd is available.", "Silnik slskd jest dostępny."),
    NetworkLoginUnavailable => ("Login state unavailable", "Stan logowania niedostępny"),
    AccountSaveFirst => ("Save your Soulseek username and password before connecting.", "Najpierw zapisz login i hasło do Soulseek, potem kliknij Połącz."),
    NetworkConnectRequested => (
        "Connect requested. Status updates automatically.",
                "Zlecono połączenie. Stan odświeża się automatycznie.",
    ),
    NetworkRestartRequested => (
        "slskd restarted its connection attempt.",
        "slskd rozpoczął próbę połączenia od nowa.",
    ),
    NetworkDisconnectRequested => ("Disconnect requested. Status updates automatically.", "Zlecono rozłączenie. Stan odświeża się automatycznie."),
    NetworkStale => (
        "The slskd settings changed, so nothing was sent. The status was read again.",
        "Ustawienia slskd się zmieniły, więc nic nie wysłano. Stan odczytano ponownie.",
    ),
    NetworkUnknownOutcome => (
        "No answer: the command may or may not have been applied. It was not repeated; the status was read again.",
        "Brak odpowiedzi: polecenie mogło, ale nie musiało zadziałać. Nie powtórzono go; stan odczytano ponownie.",
    ),
    NetworkAccountHeading => ("Soulseek account", "Konto Soulseek"),
    // settings: the managed Soulseek account (D-307)
    AccountIntro => (
        "Your Soulseek network login. Aether writes it into the configuration of the slskd engine it manages; slskd uses it at the next Connect. Saving never connects.",
        "Twój login do sieci Soulseek. Aether zapisuje go w konfiguracji zarządzanego silnika slskd; slskd użyje go przy następnym połączeniu. Zapis nigdy nie łączy.",
    ),
    AccountUsernameLabel => ("Soulseek username", "Nazwa użytkownika Soulseek"),
    AccountPasswordLabel => ("Soulseek password", "Hasło Soulseek"),
    AccountPasswordKeepPlaceholder => (
        "Leave blank to keep the saved password",
        "Zostaw puste, aby zachować zapisane hasło",
    ),
    AccountPasswordNewPlaceholder => ("Password", "Hasło"),
    AccountPasswordSaved => ("A password is saved.", "Hasło jest zapisane."),
    AccountNoPassword => ("No password is saved yet.", "Nie zapisano jeszcze hasła."),
    AccountSave => ("Save account", "Zapisz konto"),
    AccountExternal => (
        "This slskd is not the engine Aether manages. Set its Soulseek account in that slskd's own configuration, then use Connect here.",
        "Ten slskd nie jest silnikiem zarządzanym przez Aether. Ustaw jego konto Soulseek we własnej konfiguracji tego slskd, a potem użyj tutaj Połącz.",
    ),
    AccountKeyNotInFile => (
        "The stored slskd API key does not belong to the managed engine, so its account cannot be edited here.",
        "Zapisany klucz API slskd nie należy do zarządzanego silnika, więc jego konta nie można tu edytować.",
    ),
    AccountFileUnavailable => (
        "The managed slskd configuration file cannot be opened.",
        "Nie można otworzyć pliku konfiguracji zarządzanego slskd.",
    ),
    AccountFileUnsafe => (
        "The managed slskd configuration file has unsafe ownership, permissions or links.",
        "Plik konfiguracji zarządzanego slskd ma niebezpiecznego właściciela, uprawnienia lub dowiązania.",
    ),
    AccountFileFormat => (
        "The managed slskd configuration is not in Aether's format; edit it manually.",
        "Konfiguracja zarządzanego slskd nie jest w formacie Aether; edytuj ją ręcznie.",
    ),
    AccountUnsupported => (
        "This server cannot edit the slskd configuration safely.",
        "Ten serwer nie może bezpiecznie edytować konfiguracji slskd.",
    ),
    AccountDebugOn => (
        "slskd runs in debug mode, which would write the password to its log. Turn debug off first.",
        "slskd działa w trybie debug, który zapisałby hasło w logu. Najpierw wyłącz debug.",
    ),
    AccountDebugAtStartup => (
        "slskd was started in debug mode and keeps logging at debug level, which would write the password to its log. Restart slskd with debug off first.",
        "slskd uruchomiono w trybie debug i nadal loguje na poziomie debug, co zapisałoby hasło w logu. Najpierw uruchom slskd ponownie z wyłączonym debug.",
    ),
    AccountAutoConnect => (
        "slskd would connect to Soulseek by itself when it starts. Set flags.no_connect to true in its configuration and restart slskd first.",
        "slskd połączyłby się z Soulseek sam przy starcie. Najpierw ustaw flags.no_connect na true w jego konfiguracji i uruchom slskd ponownie.",
    ),
    AccountConfigWatchOff => (
        "slskd does not watch its configuration file, so a change would not apply.",
        "slskd nie obserwuje swojego pliku konfiguracji, więc zmiana by nie zadziałała.",
    ),
    AccountOverriddenRefused => (
        "Another slskd setting (environment or command line) overrides the account in its configuration file.",
        "Inne ustawienie slskd (zmienna środowiskowa lub wiersz poleceń) nadpisuje konto z pliku konfiguracji.",
    ),
    AccountDisconnectFirst => (
        "Disconnect from Soulseek before changing the account.",
        "Przed zmianą konta rozłącz się z Soulseek.",
    ),
    AccountConflict => (
        "The slskd configuration changed meanwhile, so nothing was replaced. Try again.",
        "Konfiguracja slskd zmieniła się w międzyczasie, więc niczego nie zastąpiono. Spróbuj ponownie.",
    ),
    AccountForeignBackup => (
        "Another file holds the backup name next to the slskd configuration; nothing was written.",
        "Nazwę kopii zapasowej obok konfiguracji slskd zajmuje inny plik; niczego nie zapisano.",
    ),
    AccountPasswordRequired => (
        "A new username needs its password.",
        "Nowa nazwa użytkownika wymaga hasła.",
    ),
    AccountInvalidUsername => (
        "The username must be 1–64 bytes, without control characters or spaces at either end.",
        "Nazwa użytkownika musi mieć 1–64 bajty, bez znaków sterujących i spacji na początku lub końcu.",
    ),
    AccountInvalidPassword => (
        "The password must be 1–256 bytes, without control characters.",
        "Hasło musi mieć 1–256 bajtów, bez znaków sterujących.",
    ),
    AccountAdminKeyRequired => (
        "slskd refused: reading its settings needs an slskd API key with the administrator role.",
        "slskd odmówił: odczyt jego ustawień wymaga klucza API slskd z rolą administratora.",
    ),
    AccountSavedUsernameShown => (
        "Saved to the slskd configuration. slskd shows the new username; the password is checked when you Connect.",
        "Zapisano w konfiguracji slskd. slskd pokazuje nową nazwę użytkownika; hasło zostanie sprawdzone przy połączeniu.",
    ),
    AccountSavedReloadUnknown => (
        "The new password is saved in the slskd configuration file. slskd may still use the previous password until it reloads the file, so a successful Connect does not prove the new password.",
        "Nowe hasło zapisano w pliku konfiguracji slskd. slskd może nadal używać poprzedniego hasła, dopóki nie przeładuje pliku, więc udane połączenie nie dowodzi, że nowe hasło działa.",
    ),
    AccountSavedNotLoaded => (
        "Saved to the slskd configuration, but slskd has not shown the change yet. Check the account again before connecting.",
        "Zapisano w konfiguracji slskd, ale slskd jeszcze nie pokazuje zmiany. Przed połączeniem sprawdź konto ponownie.",
    ),
    AccountSavedOverridden => (
        "Saved to the slskd configuration, but another slskd setting overrides the username. Check slskd's environment or command line.",
        "Zapisano w konfiguracji slskd, ale inne ustawienie slskd nadpisuje nazwę użytkownika. Sprawdź zmienne środowiskowe lub wiersz poleceń slskd.",
    ),
    AccountNotDurable => (
        "The file was replaced but may not survive a power loss.",
        "Plik zastąpiono, ale może nie przetrwać utraty zasilania.",
    ),
    AccountBusyAfterSave => (
        "slskd started connecting right after the save.",
        "slskd zaczął się łączyć tuż po zapisie.",
    ),
    AccountUnchanged => ("Nothing changed.", "Nic się nie zmieniło."),
    AccountUnknownOutcome => (
        "No answer: the account may or may not have been saved. It was not sent again; the account was read again.",
        "Brak odpowiedzi: konto mogło, ale nie musiało zostać zapisane. Nie wysłano go ponownie; konto odczytano ponownie.",
    ),
    AccountStale => (
        "The slskd settings changed, so nothing was saved. The account was read again.",
        "Ustawienia slskd się zmieniły, więc niczego nie zapisano. Konto odczytano ponownie.",
    ),
    NetworkMountNote => (
        "Finished downloads are imported from slskd's completed-downloads folder, which this server must be able to read. For an slskd on another machine that means a shared folder mounted here; its web address alone is not enough.",
        "Ukończone pobrania są importowane z folderu ukończonych pobrań slskd, który ten serwer musi móc odczytać. Dla slskd na innej maszynie oznacza to udostępniony folder zamontowany tutaj; sam adres www nie wystarczy.",
    ),
    SlskdAdvanced => (
        "Advanced: slskd engine address and API key",
        "Zaawansowane: adres silnika slskd i klucz API",
    ),
    SoulseekNetworkOffline => (
        "Search is off: slskd is not signed in to the Soulseek network.",
        "Wyszukiwanie jest wyłączone: slskd nie jest zalogowany do sieci Soulseek.",
    ),
    SoulseekConnectInSettings => (
        "Check or connect it in Settings",
        "Sprawdź lub połącz w Ustawieniach",
    ),
    // Soulseek search and downloads page (admin on the main profile only)
    NavSoulseek => ("Soulseek", "Soulseek"),
    SoulseekTitle => ("Soulseek downloads", "Pobieranie z Soulseek"),
    SoulseekPageIntro => (
        "Search files other Soulseek users share, through your slskd, and download single audio files into your library.",
        "Wyszukuj pliki udostępniane przez innych użytkowników Soulseek (przez Twój slskd) i pobieraj pojedyncze pliki audio do biblioteki.",
    ),
    SoulseekLimitations => (
        "One audio file per request, up to 1 GiB. It is saved as artist folder / album folder / the sharer's file name; nothing is renamed or tagged for you, and shared files may be mislabelled.",
        "Jeden plik audio na zlecenie, do 1 GiB. Zapisywany jest jako folder wykonawcy / folder albumu / nazwa pliku od udostępniającego; nic nie jest za Ciebie zmieniane ani tagowane, a udostępnione pliki mogą być źle opisane.",
    ),
    SoulseekAdminOnly => (
        "Only the administrator's main profile can search and download from Soulseek.",
        "Tylko główny profil administratora może wyszukiwać i pobierać z Soulseek.",
    ),
    SoulseekUnavailable => (
        "Soulseek downloads are not available on this server right now. They need slskd turned on with an address in Settings, and the server started with its slskd completed-downloads folder configured.",
        "Pobieranie z Soulseek nie jest teraz dostępne na tym serwerze. Wymaga włączonego slskd z adresem w Ustawieniach oraz serwera uruchomionego ze skonfigurowanym folderem ukończonych pobrań slskd.",
    ),
    SoulseekOpenSettings => ("Open slskd settings", "Otwórz ustawienia slskd"),
    SoulseekQueryLabel => ("Search Soulseek", "Szukaj w Soulseek"),
    SoulseekQueryPlaceholder => ("Artist, album or song", "Wykonawca, album lub utwór"),
    SoulseekSearchButton => ("Search", "Szukaj"),
    SoulseekQueryRequired => ("Type something to search for", "Wpisz, czego szukać"),
    SoulseekQueryTooLong => (
        "The search text is too long (200 characters at most)",
        "Tekst wyszukiwania jest za długi (najwyżej 200 znaków)",
    ),
    SoulseekSearching => ("Searching…", "Szukam…"),
    SoulseekSearchDone => ("Search finished", "Wyszukiwanie zakończone"),
    SoulseekSearchStopped => (
        "Stopped following this search; the results shown may be incomplete.",
        "Przestałem śledzić to wyszukiwanie; pokazane wyniki mogą być niepełne.",
    ),
    SoulseekSearchExpired => (
        "This search is no longer available. Search again.",
        "To wyszukiwanie nie jest już dostępne. Wyszukaj ponownie.",
    ),
    SoulseekNoResults => ("No files found", "Nie znaleziono plików"),
    SoulseekChoose => ("Choose", "Wybierz"),
    SoulseekSharedBy => ("Shared by", "Udostępnia"),
    SoulseekDownloadHeading => ("Download to your library", "Pobierz do biblioteki"),
    SoulseekArtistLabel => ("Artist folder", "Folder wykonawcy"),
    SoulseekAlbumLabel => ("Album folder", "Folder albumu"),
    SoulseekSuggestedNote => (
        "Filled in from the sharer's folder names only where they were valid. Check them: they become folders in your library.",
        "Uzupełnione z nazw folderów udostępniającego tylko tam, gdzie były poprawne. Sprawdź je: staną się folderami w Twojej bibliotece.",
    ),
    SoulseekDestinationLabel => ("Saved as", "Zapisane jako"),
    SoulseekDownloadButton => ("Download", "Pobierz"),
    SoulseekCloseChoice => ("Choose another file", "Wybierz inny plik"),
    SoulseekNameRequired => ("Enter a folder name", "Podaj nazwę folderu"),
    SoulseekNameSpaces => (
        "Remove the spaces at the start or end",
        "Usuń spacje z początku lub końca",
    ),
    SoulseekNameTooLong => (
        "The name is too long (255 bytes at most)",
        "Nazwa jest za długa (najwyżej 255 bajtów)",
    ),
    SoulseekNameInvalid => (
        "A folder name cannot contain / or \\ or control characters, cannot be . or .., and cannot start with a drive letter",
        "Nazwa folderu nie może zawierać / ani \\ ani znaków sterujących, nie może być . ani .. i nie może zaczynać się literą dysku",
    ),
    SoulseekEmptyFile => (
        "This file is empty and cannot be downloaded",
        "Ten plik jest pusty i nie można go pobrać",
    ),
    SoulseekFileTooLarge => (
        "This file is larger than 1 GiB and cannot be downloaded",
        "Ten plik jest większy niż 1 GiB i nie można go pobrać",
    ),
    SoulseekRemoteNameInvalid => (
        "This file's name cannot be used in the library",
        "Nazwy tego pliku nie można użyć w bibliotece",
    ),
    SoulseekQueued => ("Download requested", "Zlecono pobranie"),
    SoulseekEnqueueUnknown => (
        "No answer from the server: the request may or may not have been stored. Check the list below before trying again.",
        "Brak odpowiedzi serwera: zlecenie mogło, ale nie musiało zostać zapisane. Sprawdź listę poniżej, zanim spróbujesz ponownie.",
    ),
    SoulseekDownloadsHeading => ("Downloads and history", "Pobieranie i historia"),
    SoulseekActiveTab => ("Active", "Aktywne"),
    SoulseekHistoryTab => ("History", "Historia"),
    SoulseekActiveEmpty => ("No active requests among the last 50. Finished downloads are in History.", "Brak aktywnych zleceń wśród ostatnich 50. Zakończone pobrania znajdziesz w Historii."),
    SoulseekHistoryEmpty => ("No finished downloads among the last 50 requests.", "Brak zakończonych pobrań wśród ostatnich 50 zleceń."),
    SoulseekDownloadsNote => (
        "Your profile's last 50 requests, stored on the server. Active requests refresh automatically; status shows the processing stage, not a byte percentage.",
        "Ostatnie 50 zleceń Twojego profilu, zapisane na serwerze. Aktywne pobrania odświeżają się automatycznie; stan pokazuje etap, nie procent pobranych bajtów.",
    ),
    SoulseekFollowStopped => (
        "Stopped refreshing on its own; use Refresh to check again.",
        "Automatyczne odświeżanie zatrzymane; użyj Odśwież, aby sprawdzić ponownie.",
    ),
    SoulseekCancel => ("Cancel download", "Anuluj pobieranie"),
    SoulseekCancelledNow => ("Download cancelled", "Anulowano pobieranie"),
    SoulseekCancelPending => (
        "Cancellation requested. It takes effect only if the file has not been added to the library yet.",
        "Poproszono o anulowanie. Zadziała tylko, jeśli plik nie został jeszcze dodany do biblioteki.",
    ),
    SoulseekNeedsPersonHelp => (
        "The server could not tell whether this transfer or its addition to the library happened, so nothing is retried. Check slskd and your library folder, then settle it here. It is never marked as added by hand.",
        "Serwer nie mógł ustalić, czy ten transfer lub dodanie do biblioteki się odbyło, więc nic nie jest ponawiane. Sprawdź slskd i folder biblioteki, a potem rozlicz je tutaj. Nigdy nie jest ręcznie oznaczane jako dodane.",
    ),
    SoulseekMarkFailed => ("Mark as failed", "Oznacz jako nieudane"),
    SoulseekMarkCancelled => ("Mark as cancelled", "Oznacz jako anulowane"),
    SoulseekSettled => ("Download settled", "Rozliczono pobranie"),
    SoulseekReasonLabel => ("Reason", "Powód"),
    DlStateRequested => ("Waiting", "Oczekuje"),
    DlStateEnqueueSent => ("Sent to slskd", "Wysłane do slskd"),
    DlStateRemoteActive => ("Transferring", "Przesyłanie"),
    DlStateRemoteSucceeded => (
        "Transferred, waiting for the file",
        "Przesłane, czekam na plik",
    ),
    DlStatePublishing => ("Adding to the library", "Dodawanie do biblioteki"),
    DlStatePublished => ("In your library", "W bibliotece"),
    DlStatePublishedNotDurable => (
        "Added, not yet confirmed on disk",
        "Dodane, jeszcze niepotwierdzone na dysku",
    ),
    DlStateFailed => ("Failed", "Nieudane"),
    DlStateCancelled => ("Cancelled", "Anulowane"),
    DlStateNeedsReconcile => ("Needs your check", "Wymaga sprawdzenia"),
    DlFailRemoteRejected => ("The sharer refused the transfer", "Udostępniający odrzucił transfer"),
    DlFailRemoteFailed => ("The transfer failed", "Transfer się nie powiódł"),
    DlFailTimedOut => ("It took too long", "Trwało to zbyt długo"),
    DlFailSourceMissing => (
        "The file slskd finished was not found",
        "Nie znaleziono pliku ukończonego przez slskd",
    ),
    DlFailDestinationExists => (
        "A file with this name is already in the library",
        "Plik o tej nazwie już jest w bibliotece",
    ),
    DlFailIngestFailed => (
        "Adding the file to the library failed",
        "Dodanie pliku do biblioteki nie powiodło się",
    ),
    DlFailSettingsChanged => (
        "The slskd settings changed meanwhile",
        "W międzyczasie zmieniono ustawienia slskd",
    ),
    DlFailManual => ("Settled by hand", "Rozliczone ręcznie"),
    // footer (the product name and year stay outside the catalogue)
    FooterTagline => ("Your music, your way.", "Twoja muzyka, na Twój sposób."),
    // desktop sidebar
    MainNavigation => ("Main navigation", "Nawigacja główna"),
    NavigationIndex => ("Navigation Index", "Spis nawigacji"),
    PlaylistStack => ("Playlist Stack", "Stos playlist"),
    // collection: tabs, refine panel, toolbar
    TabArtists => ("Artists", "Artyści"),
    TabAlbums => ("Albums", "Albumy"),
    LibraryStatus => ("Library processing", "Przetwarzanie biblioteki"),
    LibraryStatusHint => ("Server status and counters, refreshed every 5 seconds while this section is open. Changes affect the shared library.", "Stan i liczniki serwera, odświeżane co 5 sekund podczas otwarcia sekcji. Zmiany dotyczą wspólnej biblioteki."),
    LibraryRefresh => ("Refresh status", "Odśwież stan"),
    LibraryIdle => ("Idle", "Bezczynna"), LibraryRunning => ("Running", "W trakcie"),
    LibraryPaused => ("Paused", "Wstrzymana"), LibraryStopping => ("Stopping", "Zatrzymywanie"), LibraryUnknown => ("Unknown state", "Nieznany stan"),
    LibraryPause => ("Pause", "Wstrzymaj"), LibraryResume => ("Resume", "Wznów"), LibraryStop => ("Stop", "Zatrzymaj"),
    LibrarySync => ("Process new and pending items", "Przetwórz nowe i oczekujące"), LibraryRetry => ("Retry failed and blocked work", "Ponów nieudane i zablokowane zadania"),
    LibraryAccepted => ("Command accepted. Status is re-read from the server.", "Polecenie przyjęte. Stan jest odczytywany ponownie z serwera."),
    LibraryOutcomeUnknown => ("Command outcome is unknown. Check the refreshed state before trying again; no command is retried automatically.", "Wynik polecenia jest nieznany. Sprawdź odświeżony stan przed kolejną próbą; polecenia nie są ponawiane automatycznie."),
    LibraryConfirmHint => ("Confirm this operation on the shared processing queue. Stop lets in-flight work settle; processing new work may resume paused work. Retry also includes failed podcast refreshes.", "Potwierdź operację na wspólnej kolejce. Zatrzymanie pozwala zakończyć bieżące zadania; przetwarzanie nowych może wznowić wstrzymaną pracę. Ponowienie obejmuje też błędy odświeżania podcastów."),
    LibraryConfirm => ("Confirm operation", "Potwierdź operację"),
    LibraryHung => ("Server reports no recent processing activity.", "Serwer zgłasza brak niedawnej aktywności przetwarzania."),
    LibraryArtists => ("Artists", "Artyści"), LibraryTags => ("Recording identification", "Identyfikacja nagrań"), LibraryAudio => ("Audio analysis", "Analiza audio"), LibraryVectors => ("CLAP vectors", "Wektory CLAP"), LibraryFingerprints => ("Fingerprints", "Odciski audio"), LibraryMoods => ("Moods", "Nastroje"), LibrarySimilarity => ("Similarity", "Podobieństwo"), LibraryRemoteMl => ("Analysed on ML servers", "Przeanalizowane na serwerach ML"), LibraryRemoteMlUp => ("Working:", "Działające:"), LibraryRemoteMlLocal => ("On this server:", "Na tym serwerze:"), LibraryRemoteMlSession => ("Since start:", "Od startu:"),
    LibraryPending => ("Pending:", "Oczekujące:"),
    LibraryModelHint => ("Counters are reported by the server. Zero work does not prove that a model is available; waiting and failed tasks may be counted separately.", "Liczniki pochodzą z serwera. Brak zadań nie potwierdza dostępności modelu; zadania oczekujące na zależności i błędy mogą być liczone osobno."),
    LibraryFailures => ("Processing failures", "Błędy przetwarzania"), LibraryFailuresShown => ("Shown / total failures", "Pokazane / wszystkie błędy"),
    MaintenanceTitle => ("Library maintenance", "Konserwacja biblioteki"),
    MaintenanceConcurrency => ("Enrichment request concurrency", "Równoległość zapytań wzbogacania"),
    MaintenanceConcurrencyHint => ("1–5 for external metadata requests. This does not change CPU/GPU analysis workers; no throughput is guaranteed.", "1–5 dla zewnętrznych zapytań o metadane. Nie zmienia liczby workerów analizy CPU/GPU; nie gwarantuje przepustowości."),
    MaintenanceRefresh => ("Read current limit", "Odczytaj aktualny limit"),
    MaintenanceSaved => ("Concurrency saved and read back from the server.", "Równoległość zapisana i odczytana ponownie z serwera."),
    MaintenanceReadBackFailed => ("Save was accepted, but verification failed. Read the current limit before trying again.", "Zapis przyjęty, ale weryfikacja nie powiodła się. Odczytaj aktualny limit przed kolejną próbą."),
    MaintenanceRerunTitle => ("Rebuild selected results", "Przelicz wybrane wyniki"),
    MaintenanceClears => ("Results that will be cleared:", "Wyniki, które zostaną usunięte:"),
    MaintenanceRerunWarning => ("This resets shared database results and schedules processing again. It does not delete music files, but configured downstream autotagging may run. Processing may take a long time; returned reset counts are not completed analysis.", "Resetuje wspólne wyniki w bazie i ponownie zleca przetwarzanie. Nie usuwa plików muzyki, ale może uruchomić skonfigurowany autotagger. Przetwarzanie może potrwać długo; liczby resetowanych rekordów nie oznaczają ukończonej analizy."),
    MaintenanceType => ("Type the exact step id to confirm:", "Wpisz dokładny identyfikator etapu, aby potwierdzić:"),
    MaintenanceRerun => ("Reset results and schedule processing", "Zresetuj wyniki i zleć przetwarzanie"),
    MaintenanceResetCounts => ("Reset artists / tracks / vectors (not processing completion)", "Reset artyści / utwory / wektory (nie ukończenie przetwarzania)"),
    SettingsServer => ("Server", "Serwer"),
    ServerRefresh => ("Refresh server settings", "Odśwież ustawienia serwera"),
    ServerKeyTooLong => ("The key must contain at most 200 characters.", "Klucz może mieć najwyżej 200 znaków."),
    ServerNotReported => ("Not configured or not reported by the server", "Nie ustawiono lub serwer nie raportuje wartości"),
    ServerSavedReload => ("Server accepted the save. Values are re-read from the server.", "Serwer przyjął zapis. Wartości są odczytywane ponownie z serwera."),
    ServerUnknownWrite => ("Save outcome is unknown. Refresh the settings before trying again; no write is retried automatically.", "Wynik zapisu jest nieznany. Odśwież ustawienia przed kolejną próbą; zapis nie jest ponawiany automatycznie."),
    ServerTestStored => ("Test stored key", "Sprawdź zapisany klucz"),
    ServerTestDraft => ("Test entered key", "Sprawdź wpisany klucz"),
    ServerStoredOk => ("Stored key test succeeded.", "Test zapisanego klucza zakończył się powodzeniem."),
    ServerDraftOk => ("Entered key test succeeded. This test did not save the key.", "Test wpisanego klucza zakończył się powodzeniem. Test nie zapisał klucza."),
    ServerProbeFailed => ("Fanart.tv test failed.", "Test Fanart.tv nie powiódł się."),
    ServerKeyPresent => ("A key is stored; its value is never returned.", "Klucz jest zapisany; jego wartość nie jest zwracana."),
    ServerKeyAbsent => ("No key is stored.", "Brak zapisanego klucza."),
    ServerAddress => ("Configured public address", "Skonfigurowany adres publiczny"),
    ServerStorage => ("Library root stored in the database", "Ścieżka biblioteki zapisana w bazie"),
    ServerReadOnlyHint => ("Read-only information. The public address is configured with AETHER_PUBLIC_URL. This endpoint cannot change paths or report the effective MUSIC_PATH runtime value.", "Informacje tylko do odczytu. Adres publiczny ustawia AETHER_PUBLIC_URL. Ten endpoint nie zmienia ścieżek ani nie raportuje rzeczywistej wartości MUSIC_PATH środowiska uruchomieniowego."),
    ServerUpdates => ("Update checks", "Sprawdzanie aktualizacji"),
    ServerUpdatesHint => ("Allow the daily check for new versions. This does not install updates.", "Zezwól na codzienne sprawdzanie nowych wersji. To nie instaluje aktualizacji."),
    ServerUpdatesToggle => ("Enable update checks", "Włącz sprawdzanie aktualizacji"),
    ServerSave => ("Save settings", "Zapisz ustawienia"),
    ServerFanartHint => ("Blank keeps the stored key; explicit removal clears it on Save. Tests use the entered key when present, otherwise the stored key, and never save it. A valid key alone does not enable outbound lookups.", "Puste pole zachowuje zapisany klucz; jawne usunięcie kasuje go po zapisie. Test używa wpisanego klucza, a gdy pole jest puste — zapisanego; nigdy go nie zapisuje. Poprawny klucz sam nie włącza zewnętrznych zapytań."),
    ServerFanartEnable => ("Enable Fanart.tv artwork", "Włącz grafiki Fanart.tv"),
    ServerFanartKey => ("Replacement Fanart.tv API key", "Nowy klucz API Fanart.tv"),
    ServerClearKey => ("Remove stored key on Save", "Usuń zapisany klucz przy zapisie"),
    SettingsPeople => ("Users", "Użytkownicy"),
    UsersNameRule => ("Username must be 1 to 50 characters.", "Nazwa użytkownika musi mieć od 1 do 50 znaków."),
    UsersRole => ("New account role", "Rola nowego konta"),
    UsersCreate => ("Create account", "Utwórz konto"),
    UsersRefresh => ("Refresh users", "Odśwież użytkowników"),
    UsersDeleteAction => ("Delete account", "Usuń konto"),
    UsersDeleteHint => ("To delete this account and its profile data, enter its exact username:", "Aby usunąć konto i dane jego profili, wpisz dokładną nazwę użytkownika:"),
    UsersScopeHint => ("Manage server accounts. Role is chosen at creation; you cannot delete your own account. Changing existing roles and resetting 2FA are not available here.", "Zarządzanie kontami serwera. Rolę wybierasz przy tworzeniu; nie możesz usunąć własnego konta. Zmiana istniejących ról i reset 2FA nie są tu dostępne."),
    SettingsYou => ("You", "Ty"),
    SettingsLibrary => ("Library", "Biblioteka"),
    SettingsSources => ("Sources", "Źródła"),
    PlaybackSettings => ("Playback quality", "Jakość odtwarzania"),
    PlaybackOriginal => ("Original", "Oryginalna"),
    PlaybackHigh => ("High", "Wysoka"),
    PlaybackMedium => ("Medium", "Średnia"),
    PlaybackLow => ("Low", "Niska"),
    PlaybackQualityHint => ("Saved for this profile. Applies to the next stream without interrupting the current track. If transcoding is unavailable, the server serves the original file.", "Zapis dla tego profilu. Dotyczy następnego strumienia i nie przerywa aktualnego utworu. Jeśli transkodowanie jest niedostępne, serwer wysyła oryginalny plik."),
    PlaybackSave => ("Save quality", "Zapisz jakość"),
    PlaybackSaved => ("Playback quality saved for this profile.", "Zapisano jakość odtwarzania dla tego profilu."),
    EqTitle => ("Equalizer", "Korektor dźwięku"),
    EqHint => ("Shapes the sound of everything this browser plays. Changes play at once and are saved for this profile.", "Zmienia brzmienie wszystkiego, co odtwarza ta przeglądarka. Zmiany słychać od razu i są zapisywane dla tego profilu."),
    EqEnable => ("Equalizer on", "Korektor włączony"),
    EqPreset => ("Preset", "Ustawienie"),
    EqPreamp => ("Pre-amp", "Przedwzmacniacz"),
    EqPreampShort => ("Pre", "Przedw."),
    EqGain => ("Gain", "Wzmocnienie"),
    EqReset => ("Reset to flat", "Wyzeruj"),
    EqSaved => ("Equalizer saved for this profile.", "Zapisano korektor dla tego profilu."),
    EqIos => ("Boosted bands lower the overall level to avoid distortion. On iPhone and iPad, music may stop when the screen locks while the equalizer is on.", "Podbite pasma obniżają ogólną głośność, żeby dźwięk nie przesterował. Na iPhonie i iPadzie muzyka może się zatrzymać po zablokowaniu ekranu, gdy korektor jest włączony."),
    EqFlat => ("Flat", "Płaski"),
    EqBass => ("Bass boost", "Więcej basu"),
    EqTreble => ("Treble boost", "Więcej sopranów"),
    EqVocal => ("Vocal", "Wokal"),
    EqRock => ("Rock", "Rock"),
    EqPop => ("Pop", "Pop"),
    EqJazz => ("Jazz", "Jazz"),
    EqClassical => ("Classical", "Klasyczna"),
    EqElectronic => ("Electronic", "Elektroniczna"),
    EqLoudness => ("Loudness", "Loudness"),
    EqCustom => ("Custom", "Własne"),
    HidePlaylist => ("Hide playlist for this profile", "Ukryj playlistę dla tego profilu"),
    UnhidePlaylist => ("Restore playlist for this profile", "Przywróć playlistę dla tego profilu"),
    ShowHiddenPlaylists => ("Show hidden playlists", "Pokaż ukryte playlisty"),
    PlaylistMoveUp => ("Move track up", "Przenieś utwór wyżej"),
    PlaylistMoveDown => ("Move track down", "Przenieś utwór niżej"),
    SearchTopArtist => ("Top artist · Your library", "Wyróżniony artysta · Twoja biblioteka"),
    SearchOpenArtist => ("View artist", "Otwórz wykonawcę"),
    SearchDiscoverMode => ("Discover", "Odkrywaj"),
    SearchSoulseek => ("Search Soulseek", "Szukaj w Soulseeku"),
    SearchSoulseekHelp => (
        "Look for it among other people's files and download it to your library.",
        "Poszukaj wśród plików innych osób i pobierz do swojej biblioteki.",
    ),
    SearchMissing => ("Not what you were looking for?", "Nie ma tego, czego szukasz?"),
    SearchCloseSoulseek => ("Close Soulseek results", "Zamknij wyniki z Soulseeka"),
    SearchSoulseekDownloads => ("Downloads and history", "Pobierane i historia"),
    SearchMoreOutside => ("More artists, albums and podcasts", "Więcej wykonawców, albumów i podcastów"),
    SearchBackToLibrary => ("Back to your library", "Wróć do swojej biblioteki"),
    SearchDiscoverHint => ("Artists from MusicBrainz and podcasts from Apple's catalogue (up to 8 shows; open a preview before following).", "Wykonawcy z MusicBrainz i podcasty z katalogu Apple (do 8 audycji; przed obserwowaniem otwórz podgląd)."),
    SearchAll => ("All", "Wszystko"),
    SearchFilters => ("Filter search results", "Filtruj wyniki wyszukiwania"),
    SearchGroupLimit => ("Maximum results per group", "Maksymalna liczba wyników w grupie"),
    SearchFollowedHint => ("Podcast results come from shows followed by this profile.", "Wyniki podcastów pochodzą z audycji obserwowanych przez ten profil."),
    TabTracks => ("Tracks", "Utwory"),
    Refine => ("Refine", "Dostosuj"),
    RefineButton => ("Refine: sort and per-page options", "Dostosuj: sortowanie i liczba na stronie"),
    RefineOptions => ("Refine options", "Opcje widoku"),
    CloseRefinePanel => ("Close refine panel", "Zamknij opcje widoku"),
    RefinementsActive => ("Refinements active", "Zmieniono opcje widoku"),
    SortBy => ("Sort by", "Sortuj według"),
    ItemsPerPage => ("Items per page", "Pozycji na stronie"),
    SortNameAsc => ("Name (A–Z)", "Nazwa (A–Z)"),
    SortNameDesc => ("Name (Z–A)", "Nazwa (Z–A)"),
    SortYearNewest => ("Year (Newest)", "Rok (od najnowszych)"),
    SortMostTracks => ("Most Tracks", "Najwięcej utworów"),
    ShuffleLibrary => ("Shuffle entire library", "Odtwarzaj losowo całą bibliotekę"),
    /// Tooltip form (lower-cased by [`Msg::hint`]).
    ShuffleLibraryHint => ("Shuffle library", "Losowo z biblioteki"),
    // collection: empty states and toasts
    NoArtistsYet => ("No artists yet", "Nie ma jeszcze artystów"),
    NoArtistsHelp => (
        "Put music in the server's music directory and press the sync button to scan it.",
        "Umieść muzykę w katalogu muzyki serwera i naciśnij przycisk synchronizacji, aby ją zeskanować.",
    ),
    NoAlbums => ("No albums", "Brak albumów"),
    NoTracks => ("No tracks", "Brak utworów"),
    NothingHereYet => ("Nothing here yet.", "Na razie nic tu nie ma."),
    AlbumHasNoTracks => ("This album has no tracks", "Ten album nie ma utworów"),
    PlaylistHasNoTracks => ("This playlist has no tracks", "Ta playlista nie ma utworów"),
    // pagination
    Pagination => ("Pagination", "Stronicowanie"),
    FirstPage => ("First page", "Pierwsza strona"),
    PreviousPage => ("Previous page", "Poprzednia strona"),
    NextPage => ("Next page", "Następna strona"),
    LastPage => ("Last page", "Ostatnia strona"),
    // search
    TypeToSearch => ("Type to search", "Zacznij pisać, aby wyszukać"),
    TypeToSearchHelp => (
        "Use the search bar above to find music, artists, and albums",
        "Użyj pola wyszukiwania powyżej, aby znaleźć muzykę, artystów i albumy",
    ),
    NoMatches => ("No matches found", "Nic nie znaleziono"),
    NoMatchesHelp => (
        "Try a different search term or check your spelling",
        "Spróbuj wyszukać coś innego lub sprawdź pisownię",
    ),
    // track rows
    ColumnTitle => ("Title", "Tytuł"),
    ColumnAlbum => ("Album", "Album"),
    ColumnDuration => ("Duration", "Czas"),
    ColumnActions => ("Actions", "Akcje"),
    AddToPlaylist => ("Add to playlist", "Dodaj do playlisty"),
    AddAlbumToPlaylist => ("Add album to playlist", "Dodaj album do playlisty"),
    NoPlaylistsPicker => (
        "No playlists yet: create one on the Playlists page.",
        "Nie masz jeszcze playlist: utwórz ją na stronie Playlisty.",
    ),
    // playlists
    YourLibrary => ("Your library", "Twoja biblioteka"),
    Create => ("Create", "Utwórz"),
    Close => ("Close", "Zamknij"),
    PlaylistNamePlaceholder => ("Playlist name...", "Nazwa playlisty…"),
    NoPlaylistsYet => ("No playlists yet", "Nie masz jeszcze playlist"),
    NoPlaylistsHelp => (
        "Create one to start organising your music",
        "Utwórz pierwszą, aby uporządkować swoją muzykę",
    ),
    AllPlaylists => ("All Playlists", "Wszystkie playlisty"),
    EnterPlaylistName => ("Enter a playlist name", "Wpisz nazwę playlisty"),
    PlaylistNameTooLong => (
        "Playlist name must be at most 200 characters",
        "Nazwa playlisty może mieć najwyżej 200 znaków",
    ),
    PlaylistEyebrow => ("Playlist", "Playlista"),
    PlaylistName => ("Playlist name", "Nazwa playlisty"),
    ExpandPlayer => ("Expand player", "Rozwiń odtwarzacz"),
    FullPlayer => ("Now playing", "Teraz odtwarzane"),
    ClosePlayer => ("Close player", "Zamknij odtwarzacz"),
    Lyrics => ("Lyrics", "Tekst utworu"),
    NoLyrics => ("No lyrics available", "Brak tekstu utworu"),
    LyricsFailed => ("Could not load lyrics", "Nie udało się wczytać tekstu"),
    ShufflePlay => ("Shuffle play", "Odtwarzaj losowo"),
    MakePrivate => ("Make private", "Ustaw jako prywatną"),
    MakePublic => ("Make public", "Ustaw jako publiczną"),
    DeletePlaylist => ("Delete playlist", "Usuń playlistę"),
    DeletePlaylistQuestion => ("Delete Playlist?", "Usunąć playlistę?"),
    Delete => ("Delete", "Usuń"),
    EmptyPlaylist => ("Empty Playlist", "Pusta playlista"),
    NoTracksYet => ("No tracks yet", "Nie ma jeszcze utworów"),
    AddTracksToStart => ("Add some tracks to get started", "Dodaj utwory, aby zacząć"),
    RemoveFromPlaylist => ("Remove from playlist", "Usuń z playlisty"),
    // shared retry/again actions
    Retry => ("Retry", "Ponów"),
    TryAgain => ("Try again", "Spróbuj ponownie"),
    // radio (server-named mood/genre stations stay as received)
    RadioTagline => ("Endless shuffles from your own music", "Niekończące się losowanie z Twojej muzyki"),
    QuickStart => ("Quick Start", "Szybki start"),
    ByMood => ("By Mood", "Według nastroju"),
    ByGenre => ("By Genre", "Według gatunku"),
    ByDecade => ("By Decade", "Według dekady"),
    StationShuffleAll => ("Shuffle All", "Wszystko losowo"),
    StationShuffleAllLine => ("Your entire library", "Cała Twoja biblioteka"),
    StationWorkout => ("Workout", "Trening"),
    StationWorkoutLine => ("High energy tracks", "Utwory pełne energii"),
    StationDiscovery => ("Discovery", "Odkrycia"),
    StationDiscoveryLine => ("Lesser-played gems", "Rzadziej grane perełki"),
    FavoritesPlaylist => ("Favourites", "Ulubione"),
    AddToFavorites => ("Add to favourites", "Dodaj do ulubionych"),
    RemoveFromFavorites => ("Remove from favourites", "Usuń z ulubionych"),
    FavoritesFailed => ("Favourites could not be changed", "Nie udało się zmienić ulubionych"),
    StationFavorites => ("Favorites", "Ulubione"),
    StationFavoritesLine => ("Most played", "Najczęściej grane"),
    StationsLoadFailed => ("Could not load the stations.", "Nie udało się wczytać stacji."),
    RetryStations => ("Retry loading the stations", "Ponów wczytywanie stacji"),
    StationsAppearLater => (
        "Genre and decade stations appear once your library has enough tracks for them.",
        "Stacje gatunków i dekad pojawią się, gdy w bibliotece będzie dla nich dość utworów.",
    ),
    StationStartFailed => ("Failed to start radio station", "Nie udało się uruchomić stacji radiowej"),
    // mixes (mix names and descriptions stay as received)
    MadeForYou => ("Made For You", "Dla Ciebie"),
    RefreshMixes => ("Refresh mixes", "Odśwież miksy"),
    Refresh => ("Refresh", "Odśwież"),
    Refreshing => ("Refreshing...", "Odświeżanie…"),
    MixesRefreshFailed => ("Failed to refresh mixes", "Nie udało się odświeżyć miksów"),
    MixNotFound => ("Mix not found", "Nie znaleziono miksu"),
    MixGone => (
        "This mix no longer exists. Rebuilding mixes replaces them with new ones.",
        "Ten miks już nie istnieje. Przebudowa miksów zastępuje je nowymi.",
    ),
    MixLoadFailed => ("Couldn't load this mix", "Nie udało się wczytać tego miksu"),
    ServerNoAnswer => (
        "The server didn't answer. Try again in a moment.",
        "Serwer nie odpowiedział. Spróbuj ponownie za chwilę.",
    ),
    MixEyebrow => ("Mix", "Miks"),
    // album and artist pages
    AlbumEyebrow => ("Album", "Album"),
    ArtistEyebrow => ("Artist", "Wykonawca"),
    AlbumNotFound => ("Album not found", "Nie znaleziono albumu"),
    AlbumGone => (
        "This album isn't in your library.",
        "Tego albumu nie ma w Twojej bibliotece.",
    ),
    AlbumLoadFailed => ("Couldn't load this album", "Nie udało się wczytać tego albumu"),
    ArtistNotFound => ("Artist not found", "Nie znaleziono wykonawcy"),
    ArtistGone => (
        "This artist isn't in your library.",
        "Tego wykonawcy nie ma w Twojej bibliotece.",
    ),
    ArtistLoadFailed => ("Couldn't load this artist", "Nie udało się wczytać tego wykonawcy"),
    ArtistAbout => ("About", "O wykonawcy"),
    Discography => ("Discography", "Dyskografia"),
    ArtistNotInLibrary => ("Not in your library", "Brak w bibliotece"),
    DiscoverInLibrary => ("Open in your library", "Otwórz w bibliotece"),
    DiscoverNoAlbums => ("MusicBrainz lists no albums or EPs for this artist.", "MusicBrainz nie zna albumów ani EP tego wykonawcy."),
    DiscoverArtists => ("Artists", "Wykonawcy"),
    DiscoverAlbums => ("Albums", "Albumy"),
    DiscoverSongs => ("Songs", "Utwory"),
    DiscoverInLibraryBadge => ("In library", "W bibliotece"),
    AlbumTrackMissing => ("Not in your library", "Brak w bibliotece"),
    ArtistGrab => ("Download", "Pobierz"),
    GrabAlbum => ("Download the album", "Pobierz album"),
    GrabTrack => ("Download this song from Soulseek", "Pobierz ten utwór z Soulseek"),
    SearchOutsideLibrary => ("Outside your library", "Spoza biblioteki"),
    DiscoverNoTracks => ("MusicBrainz lists no songs for this album.", "MusicBrainz nie podaje utworów tego albumu."),
    Breadcrumbs => ("You are here", "Jesteś tutaj"),
    GrabQuality => ("Quality", "Jakość"),
    GrabQualityBest => ("Best available", "Najlepsza dostępna"),
    GrabQualityLossless => ("Lossless only (FLAC)", "Tylko bezstratna (FLAC)"),
    GrabQualityMp3 => ("MP3 (320 first)", "MP3 (najpierw 320)"),
    ArtistGrabSearching => ("Searching Soulseek…", "Szukam w Soulseek…"),
    ArtistGrabNotFound => ("Not found on Soulseek", "Brak w Soulseek"),
    ArtistGrabFailed => ("Download failed", "Nie udało się pobrać"),
    ArtistRadio => ("Start artist radio", "Uruchom radio wykonawcy"),
    ArtistRadioTooFew => (
        "Not enough similar music in your library for artist radio",
        "Za mało podobnej muzyki w bibliotece na radio wykonawcy",
    ),
    SortDateAdded => ("Date added (recent)", "Data dodania (najnowsze)"),
    SortDiscography => ("Sort discography", "Sortuj dyskografię"),
    FansAlsoLike => ("Fans also like", "Fani słuchają też"),
    ArtistNoAlbums => (
        "No albums by this artist in your library yet.",
        "W Twojej bibliotece nie ma jeszcze albumów tego wykonawcy.",
    ),
    MixAlreadySaved => (
        "You've already saved this mix as a playlist.",
        "Ten miks jest już zapisany jako playlista.",
    ),
    Saving => ("Saving...", "Zapisywanie…"),
    SaveAsPlaylist => ("Save as Playlist", "Zapisz jako playlistę"),
    MixIsEmpty => ("This mix is empty", "Ten miks jest pusty"),
    BackToMixes => ("Back to Mixes", "Wróć do miksów"),
    // vibe (track metadata, search text and mood keys stay as they are)
    VibeOff => ("Vibe is not available on this server", "Klimat nie jest dostępny na tym serwerze"),
    VibeOffDetail => (
        "The vibe map and sound matching need the music analysis model (vibe embeddings). Once an admin provisions it and the library is analysed, your tracks appear here.",
        "Mapa klimatu i dopasowywanie brzmienia wymagają modelu analizy muzyki (osadzenia klimatu). Gdy administrator go udostępni, a biblioteka zostanie przeanalizowana, pojawią się tu Twoje utwory.",
    ),
    ChartingLibrary => ("Charting your library", "Tworzenie mapy Twojej biblioteki"),
    WebGlUnavailable => (
        "This browser cannot draw the map because WebGL is turned off or unavailable.",
        "Ta przeglądarka nie może narysować mapy, bo WebGL jest wyłączony lub niedostępny.",
    ),
    VibePanel => ("Vibe panel", "Panel klimatu"),
    StartListening => (
        "Start listening to see what's playing here",
        "Zacznij słuchać, a tu zobaczysz, co gra",
    ),
    ShowWholeLibrary => ("Show the whole library", "Pokaż całą bibliotekę"),
    SoundFeaturesTitle => ("Getting your sound features ready", "Przygotowywanie cech brzmienia"),
    BuildingMap => (
        "Building the map. Large libraries take a few minutes.",
        "Trwa budowanie mapy. Duże biblioteki wymagają kilku minut.",
    ),
    MapLoadFailed => ("The music map did not load", "Nie udało się wczytać mapy muzyki"),
    NoVibeTracks => ("No tracks with vibe analysis yet", "Nie ma jeszcze utworów z analizą klimatu"),
    RunEnrichment => (
        "Run enrichment to analyse your library; tracks appear here as they finish.",
        "Uruchom wzbogacanie, aby przeanalizować bibliotekę; utwory pojawią się tu w miarę postępu.",
    ),
    MapStillBuilding => (
        "The map is still being built; try again later.",
        "Mapa wciąż jest budowana; spróbuj ponownie później.",
    ),
    NoMatchesYet => ("No matches for this track yet", "Nie ma jeszcze dopasowań dla tego utworu"),
    CouldNotPlayTrack => ("Couldn't play this track", "Nie udało się odtworzyć tego utworu"),
    VibeMapLabel => (
        "Your library mapped by vibe. Use the search box to open a track with the keyboard.",
        "Twoja biblioteka na mapie klimatu. Użyj pola wyszukiwania, aby otworzyć utwór z klawiatury.",
    ),
    ClearSearch => ("Clear search", "Wyczyść wyszukiwanie"),
    VibeSearchPlaceholder => ("Find a track, artist or a sound", "Znajdź utwór, wykonawcę lub brzmienie"),
    VibeSearchLabel => ("Search tracks, artists or sounds", "Szukaj utworów, wykonawców lub brzmień"),
    ListeningForSound => (
        "Listening for tracks that sound like it…",
        "Szukanie utworów o podobnym brzmieniu…",
    ),
    SoundSearchOff => (
        "Sound search is not available on this server",
        "Wyszukiwanie po brzmieniu nie jest dostępne na tym serwerze",
    ),
    SoundsLikeIt => ("Sounds like it", "Podobne brzmienie"),
    MatchingTracks => ("Matching tracks", "Pasujące utwory"),
    MoodsInLibrary => ("Moods in your library", "Nastroje w Twojej bibliotece"),
    VibeHintTitle => ("This is your music, mapped by vibe.", "To Twoja muzyka na mapie klimatu."),
    VibeHintBody => (
        "Click a point: details, play, matching tracks · Search: by name or by sound · Moods: light them up",
        "Kliknij punkt: szczegóły, odtwarzanie, pasujące utwory · Szukaj: po nazwie lub brzmieniu · Nastroje: podświetl je",
    ),
    Dismiss => ("Dismiss", "Ukryj"),
    CloseTrackDetails => ("Close track details", "Zamknij szczegóły utworu"),
    PlayThisTrack => ("Play this track", "Odtwórz ten utwór"),
    BuildVibePlaylist => (
        "Build vibe playlist from this track",
        "Utwórz kolejkę w klimacie tego utworu",
    ),
    MatchVibe => ("Match Vibe", "Dopasuj klimat"),
    SongPath => ("Song path", "Ścieżka"),
    SongPathFromHere => (
        "Play a song path from this track to another",
        "Odtwórz ścieżkę od tego utworu do innego",
    ),
    SongPathPickEnd => (
        "Song path: pick the end track on the map or in the search",
        "Ścieżka: wybierz utwór końcowy na mapie lub w wyszukiwarce",
    ),
    FindingPath => ("Finding a path…", "Szukanie ścieżki…"),
    Blend => ("Blend", "Mieszanka"),
    OpenBlend => ("Blend tracks into a new vibe", "Połącz utwory w nowy klimat"),
    CloseBlend => ("Close blend", "Zamknij mieszankę"),
    MoreLike => ("More like", "Więcej jak"),
    LessLike => ("Less like", "Mniej jak"),
    BlendHowTo => (
        "Pick a column, then add tracks with the search above.",
        "Wybierz kolumnę i dodaj utwory wyszukiwarką powyżej.",
    ),
    BlendComputing => ("Computing…", "Obliczanie…"),
    BlendFailed => ("Failed to compute blend", "Nie udało się obliczyć mieszanki"),
    RemoveFromBlend => ("Remove from blend", "Usuń z mieszanki"),
    PathFailed => (
        "Couldn't find a path between those two tracks",
        "Nie udało się znaleźć ścieżki między tymi utworami",
    ),
    FindSimilar => ("Find tracks similar to this one", "Znajdź utwory podobne do tego"),
    Similar => ("Similar", "Podobne"),
    NotOnMapYet => ("Not on the map yet", "Jeszcze nie ma go na mapie"),
    OpenAlbum => ("Open album", "Otwórz album"),
    Energy => ("Energy", "Energia"),
    Positivity => ("Positivity", "Pozytywność"),
    FindingSimilar => (
        "Finding tracks that sound like this…",
        "Szukanie utworów o podobnym brzmieniu…",
    ),
    PlayFromHere => ("Play from here", "Odtwórz od tego miejsca"),
    SimilarityHint => ("Similarity", "Podobieństwo"),
    PlayAsVibeQueue => ("Play as vibe queue", "Odtwórz jako kolejkę klimatu"),
    MatchThisVibe => ("Match this vibe", "Dopasuj ten klimat"),
    MatchThisVibeHint => (
        "Match this vibe - find similar sounding tracks",
        "Dopasuj ten klimat - znajdź podobnie brzmiące utwory",
    ),
    // vibe mood names (display only; the API keys `moodHappy`... are never translated)
    MoodUpbeat => ("Upbeat", "Radosny"),
    MoodMelancholic => ("Melancholic", "Melancholijny"),
    MoodCalm => ("Calm", "Spokojny"),
    MoodIntense => ("Intense", "Intensywny"),
    MoodEnergetic => ("Energetic", "Energiczny"),
    MoodUnanalyzed => ("Not analysed yet", "Jeszcze nieprzeanalizowany"),
    MoodNone => ("No single mood", "Bez jednego nastroju"),
    MoodBlend => ("A mix of moods", "Mieszanka nastrojów"),
    MoodBandLabel => ("Moods", "Nastroje"),
    MoodBandHint => (
        "A song counts as a mood when it scores 1.25 standard deviations or more above your library's average for that mood. Songs that don't stand out on any one of the five are the blend.",
        "Utwór ma dany nastrój, gdy jego wynik jest co najmniej o 1,25 odchylenia standardowego wyższy od średniej Twojej biblioteki. Utwory, które nie wyróżniają się żadnym z pięciu nastrojów, tworzą mieszankę.",
    ),
    // shell: skip link, queue panel, phone drawer
    SkipToContent => ("Skip to main content", "Przejdź do głównej treści"),
    QueueEyebrow => ("Up next", "Następne"),
    QueueEmpty => ("The queue is empty", "Kolejka jest pusta"),
    NothingUpNext => (
        "Nothing up next: add songs, or play an album",
        "Nic więcej w kolejce: dodaj utwory albo odtwórz album",
    ),
    ClearQueue => ("Clear queue", "Wyczyść kolejkę"),
    ClearQueueQuestion => ("Clear the queue?", "Wyczyścić kolejkę?"),
    ShowQueue => ("Show queue", "Pokaż kolejkę"),
    CloseQueue => ("Close queue", "Zamknij kolejkę"),
    // OS media controls (fallbacks only; tags are shown as received)
    UnknownArtist => ("Unknown artist", "Nieznany wykonawca"),
    UnknownAlbum => ("Unknown album", "Nieznany album"),
    PodcastAlbum => ("Podcast", "Podcast"),
    // keyboard shortcuts (upstream KeyboardShortcutsTooltip)
    KeyboardShortcuts => ("Keyboard shortcuts", "Skróty klawiszowe"),
    KeySpace => ("Space", "Spacja"),
    ShortcutPlayPause => ("Play / pause", "Odtwórz / wstrzymaj"),
    ShortcutSeekForward => ("Seek forward 10s", "Przewiń do przodu o 10 s"),
    ShortcutSeekBackward => ("Seek backward 10s", "Przewiń do tyłu o 10 s"),
    ShortcutVolumeUp => ("Volume up 10%", "Głośniej o 10%"),
    ShortcutVolumeDown => ("Volume down 10%", "Ciszej o 10%"),
    ShortcutMute => ("Toggle mute", "Wycisz lub przywróć dźwięk"),
    ShortcutShuffle => ("Toggle shuffle", "Włącz lub wyłącz losowanie"),
    ShortcutsNote => (
        "Shortcuts work anywhere except when typing in text fields.",
        "Skróty działają wszędzie poza polami tekstowymi.",
    ),
    CollapsePanel => ("Collapse panel", "Zwiń panel"),
    MoreListen => ("Listen", "Słuchaj"),
    MoreManage => ("Manage", "Zarządzaj"),
    SyncLibraryAction => ("Sync Library", "Synchronizuj bibliotekę"),
    // podcasts (show titles, descriptions, authors, categories and feed text stay as received)
    PodcastsHeading => ("Podcasts", "Podcasty"),
    PodcastsSubtitle => (
        "Find shows by category, sample an episode, follow the ones you like",
        "Znajdź audycje według kategorii, posłuchaj odcinka i obserwuj te, które lubisz",
    ),
    RssFeedAddress => ("RSS feed address", "Adres kanału RSS"),
    FollowRssFeed => ("Follow RSS feed", "Obserwuj kanał RSS"),
    /// Client-side check of the feed address before anything is sent.
    InvalidFeedAddress => ("That isn't a valid address", "To nie jest prawidłowy adres"),
    CheckForNewEpisodes => ("Check for new episodes", "Sprawdź nowe odcinki"),
    CheckingEpisodes => ("Checking", "Sprawdzanie…"),
    CheckedForNewEpisodes => ("Checked for new episodes", "Sprawdzono nowe odcinki"),
    NoSubscribedPodcasts => ("No subscribed podcasts", "Nie obserwujesz żadnych podcastów"),
    ContinueListening => ("Continue listening", "Słuchaj dalej"),
    NewFromYourShows => ("New from your shows", "Nowe w Twoich audycjach"),
    YourShows => ("Your shows", "Twoje audycje"),
    BrowseByCategory => ("Browse by category", "Przeglądaj według kategorii"),
    TopShows => ("Top shows", "Najpopularniejsze audycje"),
    TopShowsBecause => (
        "What Apple Podcasts listeners follow",
        "Co obserwują słuchacze Apple Podcasts",
    ),
    TopShowsOnApple => ("Top shows on Apple Podcasts", "Najpopularniejsze audycje w Apple Podcasts"),
    /// The profile's own chart country select (every profile, D-319).
    PodcastChartCountry => ("Chart country", "Kraj rankingów"),
    PodcastChartCountryHint => (
        "Top shows, category charts and recommendations come from Apple Podcasts' charts for this country. This choice applies only to this profile.",
        "Najpopularniejsze audycje, rankingi kategorii i rekomendacje pochodzą z rankingów Apple Podcasts dla tego kraju. Ten wybór dotyczy tylko tego profilu.",
    ),
    /// The profile select's first option, followed by the default country's name in parentheses.
    PodcastChartCountryFollowDefault => ("Server default", "Domyślny serwera"),
    /// The server-wide default select (admin on the main profile only; upstream Settings > Podcasts).
    PodcastChartCountryServer => ("Default chart country for profiles", "Domyślny kraj rankingów dla profili"),
    PodcastChartCountryServerHint => (
        "Used by every profile that has not chosen its own chart country.",
        "Używany przez każdy profil, który nie wybrał własnego kraju rankingów.",
    ),
    PodcastChartCountrySaving => ("Saving the chart country…", "Zapisywanie kraju rankingów…"),
    PodcastChartCountrySaved => ("Chart country saved", "Zapisano kraj rankingów"),
    SectionPodcasts => ("Podcasts", "Podcasty"),
    PodcastsSettingsIntro => (
        "Where podcast discovery looks for what's popular",
        "Skąd odkrywanie podcastów bierze popularne audycje",
    ),
    CategoryFallback => ("Category", "Kategoria"),
    NoShows => ("No shows", "Brak audycji"),
    NoShowsInCategory => (
        "Apple lists no shows in this category.",
        "Apple nie podaje żadnych audycji w tej kategorii.",
    ),
    MoreShows => ("More shows", "Więcej audycji"),
    PodcastSearchPlaceholder => ("Search shows and episodes", "Szukaj audycji i odcinków"),
    PodcastSearching => ("Searching…", "Szukam…"),
    PodcastSearchResults => ("Search results", "Wyniki wyszukiwania"),
    PodcastSearchShows => ("Shows", "Audycje"),
    PodcastSearchEpisodes => ("Episodes", "Odcinki"),
    NothingFound => ("Nothing found", "Nic nie znaleziono"),
    /// The show page's eyebrow (the same word in both languages).
    PodcastEyebrow => ("Podcast", "Podcast"),
    Follow => ("Follow", "Obserwuj"),
    Following => ("Following", "Obserwujesz"),
    EpisodesHeading => ("Episodes", "Odcinki"),
    LatestEpisodes => ("Latest episodes", "Najnowsze odcinki"),
    SimilarShows => ("Similar shows", "Podobne audycje"),
    NewestFirst => ("Newest first", "Od najnowszych"),
    OldestFirst => ("Oldest first", "Od najstarszych"),
    EpisodesPrevious => ("Previous", "Poprzednie"),
    EpisodesNext => ("Next", "Następne"),
    EpisodePlayed => ("played", "odsłuchany"),
    // podcast AI-content labels: about how content was made, never about age suitability
    /// The "AI" badge (the same abbreviation in both languages).
    AiBadge => ("AI", "AI"),
    HumanBadge => ("Human", "Bez AI"),
    UnlabelledBadge => ("Unlabelled", "Bez oznaczenia"),
    /// A card subtitle's tag for a human-labelled item.
    AiByAdmin => (
        "AI-generated content, confirmed by an admin",
        "Treści wygenerowane przez AI — potwierdził administrator",
    ),
    AiByEpisodeFeed => (
        "AI-generated content, declared by the publisher for this episode",
        "Treści wygenerowane przez AI — deklaracja wydawcy dla tego odcinka",
    ),
    AiByShowFeed => (
        "AI-generated content, declared by the publisher for the show",
        "Treści wygenerowane przez AI — deklaracja wydawcy dla całej audycji",
    ),
    HumanByAdmin => (
        "No AI-generated content, confirmed by an admin",
        "Bez treści wygenerowanych przez AI — potwierdził administrator",
    ),
    HumanByEpisodeFeed => (
        "No AI-generated content, declared by the publisher for this episode",
        "Bez treści wygenerowanych przez AI — deklaracja wydawcy dla tego odcinka",
    ),
    HumanByShowFeed => (
        "No AI-generated content, declared by the publisher for the show",
        "Bez treści wygenerowanych przez AI — deklaracja wydawcy dla całej audycji",
    ),
    AiUnknownHint => (
        "No AI disclosure: not known whether AI was used",
        "Brak deklaracji: nie wiadomo, czy użyto AI",
    ),
    AiShownPill => ("Showing AI content · hide", "Treści AI widoczne · ukryj"),
    AiHiddenPill => ("AI content hidden · show", "Treści AI ukryte · pokaż"),
    MarkAsAi => ("Mark as AI", "Oznacz jako AI"),
    ConfirmHuman => ("Confirm human", "Potwierdź: bez AI"),
    ClearLabel => ("Clear label", "Usuń oznaczenie"),
    // unknown address
    PageNotFound => ("Page not found", "Nie znaleziono strony"),
    BackToLibrary => ("Back to the library", "Wróć do biblioteki"),
    // audio quality (D316)
    QualityUnknown => ("Unknown quality", "Nieznana jakość"),
    QualitySourceHint => (
        "Source file format and bit rate (the file's average, from its metadata)",
        "Format i przepływność pliku źródłowego (średnia z metadanych pliku)",
    ),
    QualityOriginalHint => (
        "Playing the original file, not transcoded (bit rate: the file's average, from its metadata)",
        "Odtwarzany jest oryginalny plik, bez transkodowania (przepływność: średnia z metadanych pliku)",
    ),
    // library organizer: folder pattern, preview, apply, undo (admin on the main profile only; D-414)
    OrgTitle => ("Library organizer", "Porządkowanie biblioteki"),
    OrgIntro => (
        "Choose how folders and file names are built, check the examples, then preview, apply or undo the moves.",
        "Ustal, jak powstają foldery i nazwy plików, sprawdź przykłady, a potem przejrzyj, zastosuj lub cofnij przeniesienia.",
    ),
    OrgAdminOnly => (
        "Only the administrator's main profile can organize the library.",
        "Porządkowanie biblioteki jest dostępne tylko dla głównego profilu administratora.",
    ),
    OrgSettingsRow => ("Folders and file names", "Foldery i nazwy plików"),
    OrgSettingsHint => (
        "The folder pattern for your files, a preview of the moves, apply and undo.",
        "Wzorzec folderów dla plików, podgląd przeniesień, zastosowanie i cofnięcie.",
    ),
    OrgOpen => ("Open the organizer", "Otwórz porządkowanie"),
    OrgPattern => ("Folder pattern", "Wzorzec folderów"),
    OrgPatternAlbum => ("Albums", "Albumy"),
    OrgPatternCompilation => ("Compilations", "Składanki"),
    OrgPatternHint => (
        "A slash starts a new folder. The file extension is added automatically.",
        "Ukośnik zaczyna nowy folder. Rozszerzenie pliku jest dodawane automatycznie.",
    ),
    OrgExamples => ("Examples from your library", "Przykłady z twojej biblioteki"),
    OrgNoExamples => ("There are no albums in the library yet.", "W bibliotece nie ma jeszcze albumów."),
    OrgVariables => ("Variables", "Zmienne"),
    OrgBracketsHint => (
        "A part in ( ) or [ ] whose variables are all empty is left out together with one space next to it: an album without a year gives \"Album\", not \"Album ()\".",
        "Część w ( ) lub [ ], której wszystkie zmienne są puste, jest pomijana razem z jedną sąsiednią spacją: album bez roku daje „Album”, a nie „Album ()”.",
    ),
    OrgVarAlbumArtist => ("Album artist", "Wykonawca albumu"),
    OrgVarArtist => ("Track artist", "Wykonawca utworu"),
    OrgVarAlbum => ("Album title", "Tytuł albumu"),
    OrgVarYear => ("Album year", "Rok albumu"),
    OrgVarTitle => ("Track title", "Tytuł utworu"),
    OrgVarTrack => (
        "Track number, two digits; 2-05 on albums with more than one disc",
        "Numer utworu, dwie cyfry; 2-05 na albumach z więcej niż jedną płytą",
    ),
    OrgVarDisc => ("Disc number", "Numer płyty"),
    OrgVarDiscTotal => ("Number of discs", "Liczba płyt"),
    OrgVarTrackTotal => ("Number of tracks on the disc, when tagged", "Liczba utworów na płycie, jeśli jest w tagach"),
    OrgSave => ("Save pattern", "Zapisz wzorzec"),
    OrgSaved => ("Pattern saved", "Wzorzec zapisany"),
    OrgDefaults => ("Restore defaults", "Przywróć domyślne"),
    OrgPreviewTitle => ("Preview and apply", "Podgląd i zastosowanie"),
    OrgPreviewMove => ("Preview organizing", "Podgląd porządkowania"),
    OrgPreviewCopy => ("Preview a copy", "Podgląd kopii"),
    OrgPreviewHint => (
        "The preview moves nothing. Files are moved inside the library folder only when you apply it.",
        "Podgląd niczego nie przenosi. Pliki są przenoszone w folderze biblioteki dopiero po zastosowaniu.",
    ),
    OrgReadOnly => (
        "The library folder is read-only, so files cannot be moved.",
        "Folder biblioteki jest tylko do odczytu, więc plików nie można przenieść.",
    ),
    OrgSaveFirst => (
        "Save the pattern first: the preview uses the saved one.",
        "Najpierw zapisz wzorzec: podgląd używa zapisanego.",
    ),
    OrgStatePlanning => ("Planning…", "Planowanie…"),
    OrgStatePreviewed => ("Preview ready", "Podgląd gotowy"),
    OrgStateApplying => ("Moving files…", "Przenoszenie plików…"),
    OrgStateDone => ("Applied", "Zastosowano"),
    OrgStateFailed => ("Failed", "Niepowodzenie"),
    OrgStateUndoing => ("Undoing…", "Cofanie…"),
    OrgStateUndone => ("Undone", "Cofnięto"),
    OrgStateSuperseded => ("Out of date", "Nieaktualny"),
    OrgModeMove => ("Move", "Przenoszenie"),
    OrgModeCopy => ("Copy", "Kopiowanie"),
    OrgCollision => ("Name taken", "Nazwa zajęta"),
    OrgCaseOnly => ("Letter case only", "Tylko wielkość liter"),
    OrgNothingToDo => ("Everything is already in place.", "Wszystko jest już na swoim miejscu."),
    OrgMore => ("Show more albums", "Pokaż więcej albumów"),
    OrgRuns => ("Recent runs", "Ostatnie przebiegi"),
    OrgNoRuns => ("No runs yet.", "Brak przebiegów."),
    OrgShow => ("Show", "Pokaż"),
    OrgNoAlbum => ("Other files", "Inne pliki"),
    OrgRowDone => ("Done", "Gotowe"),
    OrgRowSkipped => ("Skipped", "Pominięto"),
    OrgRowStaged => ("In progress", "W toku"),
    // duplicate songs and albums (admin on the main profile only; D-416)
    DupTitle => ("Duplicates", "Duplikaty"),
    DupIntro => (
        "Songs and albums you have more than once. The suggested copy to keep is marked; nothing is deleted unless you confirm it twice.",
        "Utwory i albumy, które masz więcej niż raz. Proponowana kopia do zostawienia jest oznaczona; nic nie zostanie usunięte bez podwójnego potwierdzenia.",
    ),
    DupAdminOnly => (
        "Only the administrator's main profile can manage duplicates.",
        "Duplikatami może zarządzać tylko główny profil administratora.",
    ),
    DupSettingsRow => ("Duplicate songs and albums", "Zduplikowane utwory i albumy"),
    DupSettingsHint => (
        "Find copies, see which one to keep and delete the rest.",
        "Znajdź kopie, zobacz, którą zostawić, i usuń pozostałe.",
    ),
    DupOpen => ("Find duplicates", "Znajdź duplikaty"),
    DupTabTracks => ("Songs", "Utwory"),
    DupTabAlbums => ("Albums", "Albumy"),
    DupNone => ("No duplicates found.", "Nie znaleziono duplikatów."),
    DupKeep => ("Keep", "Zostaw"),
    DupLossless => ("Lossless", "Bezstratny"),
    DupFolderCopy => ("One folder of the album", "Jeden folder albumu"),
    DupMatchRecording => ("Same recording (MusicBrainz)", "To samo nagranie (MusicBrainz)"),
    DupMatchSong => ("Same artist, title and length", "Ten sam wykonawca, tytuł i długość"),
    DupMatchReleaseGroup => ("Same release group (MusicBrainz)", "Ta sama grupa wydań (MusicBrainz)"),
    DupMatchRelease => ("Same release (MusicBrainz)", "To samo wydanie (MusicBrainz)"),
    DupMatchAlbum => ("Same album artist and title", "Ten sam wykonawca albumu i tytuł"),
    DupDeleteNote => (
        "Delete removes that copy's files from disk for good.",
        "Usuń kasuje pliki tej kopii z dysku na zawsze.",
    ),
    DupMore => ("Show more groups", "Pokaż więcej grup"),
    DupDeleted => ("Deleted. The list was refreshed.", "Usunięto. Lista została odświeżona."),
    DupQueued => (
        "The delete is waiting behind other library work; refresh later.",
        "Usuwanie czeka na inne zadania biblioteki; odśwież później.",
    ),
    // library health (admin on the main profile only; D-417)
    HealthTitle => ("Library health", "Stan biblioteki"),
    HealthIntro => (
        "What the library is missing: covers, lyrics, MusicBrainz matches and files. Each list links to the album and offers the fix that exists.",
        "Czego brakuje w bibliotece: okładek, tekstów, dopasowań MusicBrainz i plików. Każda lista prowadzi do albumu i proponuje dostępną naprawę.",
    ),
    HealthAdminOnly => (
        "Only the administrator's main profile can see the library health.",
        "Stan biblioteki widzi tylko główny profil administratora.",
    ),
    HealthSettingsRow => ("Library health", "Stan biblioteki"),
    HealthSettingsHint => (
        "Albums without a cover, lyrics or a MusicBrainz match, and missing or unreadable files.",
        "Albumy bez okładki, tekstów lub dopasowania MusicBrainz oraz brakujące i nieczytelne pliki.",
    ),
    HealthOpen => ("Check the library", "Sprawdź bibliotekę"),
    HealthNoCover => ("Albums without a cover", "Albumy bez okładki"),
    HealthNoLyrics => ("Albums with songs without lyrics", "Albumy z utworami bez tekstu"),
    HealthNoMbid => ("Albums without a MusicBrainz match", "Albumy bez dopasowania MusicBrainz"),
    HealthMissing => ("Missing files", "Brakujące pliki"),
    HealthUnreadable => ("Unreadable files", "Nieczytelne pliki"),
    HealthDuplicatesHint => ("Songs and albums you have twice", "Utwory i albumy, które masz podwójnie"),
    HealthNotes => (
        "Lyrics are fetched from LRCLIB when asked for, so most songs have none until then. Cover sizes are not stored, so small covers are not checked.",
        "Teksty są pobierane z LRCLIB dopiero na żądanie, więc do tego czasu większość utworów ich nie ma. Rozmiary okładek nie są zapisywane, więc małe okładki nie są sprawdzane.",
    ),
    HealthNone => ("Nothing to fix here.", "Nic tu do naprawy."),
    HealthFetchCover => ("Fetch the cover", "Pobierz okładkę"),
    HealthCoverQueued => (
        "Queued: the cover arrives with the artist's enrichment",
        "W kolejce: okładka przyjdzie z wzbogacaniem wykonawcy",
    ),
    HealthCoverNotNow => (
        "Enrichment does not take this artist now",
        "Wzbogacanie nie obejmie teraz tego wykonawcy",
    ),
    HealthFetchLyrics => ("Fetch the lyrics", "Pobierz teksty"),
    HealthLyricsDone => (
        "Lyrics fetched where LRCLIB had them. The list was refreshed.",
        "Pobrano teksty, które miał LRCLIB. Lista została odświeżona.",
    ),
    HealthIdentify => ("Identify", "Identyfikuj"),
    // metadata identification (admin on the main profile only; D-315 review, D-415 actions)
    IdentTitle => ("Metadata identification", "Identyfikacja metadanych"),
    IdentIntro => (
        "Search MusicBrainz for an album, compare the proposals and write the chosen one into the files. Undo restores the previous tags.",
        "Wyszukaj album w MusicBrainz, porównaj propozycje i zapisz wybraną w plikach. Cofnij przywraca poprzednie tagi.",
    ),
    IdentAdminOnly => (
        "Only the administrator's main profile can review metadata identification.",
        "Przegląd identyfikacji metadanych jest dostępny tylko dla głównego profilu administratora.",
    ),
    IdentSettingsHint => (
        "Find albums in MusicBrainz, compare the proposals and write the chosen tags into the files.",
        "Znajdź albumy w MusicBrainz, porównaj propozycje i zapisz wybrane tagi w plikach.",
    ),
    IdentReview => ("Identify albums", "Identyfikacja albumów"),
    IdentOpen => ("Open identification", "Otwórz identyfikację"),
    IdentSearchLabel => ("Artist or album", "Wykonawca lub album"),
    IdentStateFilter => ("State", "Stan"),
    IdentRecommendationFilter => ("Recommendation", "Rekomendacja"),
    IdentAll => ("All", "Wszystkie"),
    IdentShow => ("Show", "Pokaż"),
    IdentAlbums => ("Albums", "Albumy"),
    IdentEmptyList => ("No albums match these filters.", "Żaden album nie pasuje do tych filtrów."),
    IdentChooseAlbum => (
        "Choose an album to see its tracks and stored proposals.",
        "Wybierz album, aby zobaczyć jego utwory i zapisane propozycje.",
    ),
    IdentTracks => ("Tracks in the library", "Utwory w bibliotece"),
    IdentNoProposals => (
        "No proposals are stored for this album. Search MusicBrainz to find some.",
        "Dla tego albumu nie zapisano żadnych propozycji. Wyszukaj je w MusicBrainz.",
    ),
    IdentCandidates => ("Proposals", "Propozycje"),
    IdentShown => ("Shown", "Wyświetlana"),
    IdentStale => ("Stale: fetched more than 30 days ago", "Nieaktualna: pobrana ponad 30 dni temu"),
    IdentDistance => ("Distance", "Odległość"),
    IdentLength => ("Length", "Długość"),
    IdentPenalties => ("Penalties", "Kary"),
    IdentChanges => ("Changes (changed fields only)", "Zmiany (tylko zmienione pola)"),
    IdentNoChanges => ("This proposal changes no stored field.", "Ta propozycja nie zmienia żadnego zapisanego pola."),
    IdentField => ("Field", "Pole"),
    IdentTarget => ("Applies to", "Dotyczy"),
    IdentCurrent => ("Current", "Obecnie"),
    IdentProposed => ("Proposed", "Proponowane"),
    IdentWholeAlbum => ("Whole album", "Cały album"),
    IdentMapping => ("Track mapping", "Dopasowanie utworów"),
    IdentLocal => ("Local file", "Plik lokalny"),
    IdentRelease => ("Release", "Wydanie"),
    IdentMissing => ("Release tracks without a local file", "Utwory wydania bez lokalnego pliku"),
    IdentExtra => ("Local tracks not on the release", "Lokalne utwory spoza wydania"),
    IdentConflict => (
        "Applying this proposal would collide with another album already in the library:",
        "Zastosowanie tej propozycji spowodowałoby kolizję z innym albumem w bibliotece:",
    ),
    IdentUserMbidKept => (
        "A release ID set by a user is kept: applying would not replace it.",
        "Identyfikator wydania ustawiony przez użytkownika zostaje zachowany: zastosowanie go nie zastąpi.",
    ),
    IdentLastError => ("Last identification error", "Ostatni błąd identyfikacji"),
    IdentYes => ("Yes", "Tak"),
    IdentNo => ("No", "Nie"),
    IdentStateNew => ("Not identified yet", "Jeszcze nieidentyfikowany"),
    IdentStateQueued => ("Queued", "W kolejce"),
    IdentStateSearching => ("Searching", "Wyszukiwanie"),
    IdentStateProposed => ("Proposal ready", "Propozycja gotowa"),
    IdentStateNoCandidates => ("No candidates found", "Nie znaleziono kandydatów"),
    IdentStateFailed => ("Failed", "Błąd"),
    IdentStateApplying => ("Applying", "Stosowanie"),
    IdentStateApplied => ("Applied", "Zastosowano"),
    IdentStateSkipped => ("Skipped", "Pominięto"),
    IdentRecStrong => ("Strong match", "Silne dopasowanie"),
    IdentRecMedium => ("Medium match", "Średnie dopasowanie"),
    IdentRecWeak => ("Weak match", "Słabe dopasowanie"),
    IdentIssueArtistFromPath => ("Artist taken from the folder name", "Wykonawca wzięty z nazwy folderu"),
    IdentIssueAlbumFromPath => ("Album taken from the folder name", "Album wzięty z nazwy folderu"),
    IdentIssueUnknownArtist => ("Unknown artist", "Nieznany wykonawca"),
    IdentIssueUnknownAlbum => ("Unknown album", "Nieznany album"),
    IdentIssueMissingYear => ("Missing year", "Brak roku"),
    IdentIssueConflictingYears => ("Tracks disagree on the year", "Utwory mają różne lata"),
    IdentIssueMissingTrackNumbers => ("Missing track numbers", "Brak numerów utworów"),
    IdentIssueDuplicateTrackNumbers => ("Duplicate track numbers", "Powtórzone numery utworów"),
    IdentIssueFolderSplit => ("Folder holds several albums", "Folder zawiera kilka albumów"),
    IdentIssueSymlink => ("Files reached through a symbolic link", "Pliki dostępne przez dowiązanie symboliczne"),
    IdentOriginTag => ("From file tags", "Z tagów plików"),
    IdentOriginSearch => ("From a MusicBrainz search", "Z wyszukiwania w MusicBrainz"),
    IdentOriginRecording => ("From recording IDs", "Z identyfikatorów nagrań"),
    IdentOriginManual => ("Chosen manually", "Wybrana ręcznie"),
    IdentFieldAlbum => ("Album title", "Tytuł albumu"),
    IdentFieldAlbumArtist => ("Album artist", "Wykonawca albumu"),
    IdentFieldAlbumArtistSort => ("Album artist (sorting)", "Wykonawca albumu (sortowanie)"),
    IdentFieldAlbumArtistMbids => ("Album artist MBIDs", "MBID wykonawców albumu"),
    IdentFieldReleaseMbid => ("Release MBID", "MBID wydania"),
    IdentFieldReleaseGroupMbid => ("Release group MBID", "MBID grupy wydań"),
    IdentFieldDate => ("Release date", "Data wydania"),
    IdentFieldOriginalDate => ("Original release date", "Data pierwszego wydania"),
    IdentFieldYear => ("Year", "Rok"),
    IdentFieldCompilation => ("Compilation", "Składanka"),
    IdentFieldGenres => ("Genres", "Gatunki"),
    IdentFieldDisc => ("Disc", "Płyta"),
    IdentFieldDiscTotal => ("Total discs", "Liczba płyt"),
    IdentFieldTrackNo => ("Track number", "Numer utworu"),
    IdentFieldTrackTotal => ("Total tracks", "Liczba utworów"),
    IdentFieldTitle => ("Title", "Tytuł"),
    IdentFieldArtist => ("Artist", "Wykonawca"),
    IdentFieldArtistSort => ("Artist (sorting)", "Wykonawca (sortowanie)"),
    IdentFieldArtistMbids => ("Artist MBIDs", "MBID wykonawców"),
    IdentFieldRecordingMbid => ("Recording MBID", "MBID nagrania"),
    IdentFieldReleaseTrackMbid => ("Release track MBID", "MBID utworu wydania"),
    IdentActions => ("Actions", "Działania"),
    IdentSearch => ("Search MusicBrainz", "Szukaj w MusicBrainz"),
    IdentSearching => ("Searching MusicBrainz…", "Szukam w MusicBrainz…"),
    IdentWriting => ("Writing tags into the files…", "Zapisuję tagi w plikach…"),
    IdentUndoing => ("Undoing the changes…", "Cofam zmiany…"),
    IdentSkip => ("Skip", "Pomiń"),
    IdentApplyHint => (
        "Apply writes the shown proposal's tags into this album's files. Undo puts the previous tags back.",
        "Zastosuj zapisuje tagi wyświetlanej propozycji w plikach tego albumu. Cofnij przywraca poprzednie tagi.",
    ),
    IdentLookupsOff => (
        "Outbound lookups are turned off on the server, so MusicBrainz cannot be searched.",
        "Wyszukiwanie w sieci jest wyłączone na serwerze, więc nie można przeszukać MusicBrainz.",
    ),
    IdentFilesUnavailable => ("Tags cannot be written into the files", "Nie można zapisać tagów w plikach"),
    IdentLastRun => ("Last apply", "Ostatnie zastosowanie"),
    IdentOrganize => ("Organize this album", "Uporządkuj ten album"),
    IdentOrganizeHint => (
        "Prepares a move preview of this album's files under the folder pattern; nothing moves until you apply it.",
        "Przygotowuje podgląd przeniesienia plików tego albumu według wzorca folderów; nic się nie przenosi, dopóki go nie zastosujesz.",
    ),
    IdentRunQueued => ("Queued", "W kolejce"),
    IdentRunWriting => ("Writing tags", "Zapisywanie tagów"),
    IdentRunOrganizing => ("Organizing files", "Porządkowanie plików"),
    IdentRunDone => ("Done", "Gotowe"),
    IdentRunFailed => ("Failed", "Nieudane"),
    IdentRunUndoing => ("Undoing", "Cofanie"),
    IdentRunUndone => ("Undone", "Cofnięte"),
    IdentRunUndoFailed => ("Undo failed", "Cofanie nieudane"),
    // changelog
    ChangelogTitle => ("Changelog", "Dziennik zmian"),
    ChangelogIntro => (
        "Every release, newest first. Notes stay, requests stay, until the server can see they're done.",
        "Każde wydanie, od najnowszego. Notatki i prośby zostają, dopóki serwer nie zobaczy, że zostały wykonane.",
    ),
    ChangelogLoading => ("Loading the changelog…", "Wczytywanie dziennika zmian…"),
    ChangelogLoadFailed => ("Couldn't load the changelog.", "Nie udało się wczytać dziennika zmian."),
    ChangelogEmpty => ("No releases yet", "Brak wydań"),
    ChangelogEmptyText => (
        "Release notes will appear here with the first release.",
        "Informacje o wydaniach pojawią się tu wraz z pierwszym wydaniem.",
    ),
    ChangelogStillOpen => ("Still open", "Wciąż otwarte"),
    ChangelogOpenHint => (
        "Things a release asked of you that are not done yet. They close themselves when they truly happen.",
        "Rzeczy, o które prosiło wydanie, a które nie zostały jeszcze zrobione. Zamkną się same, gdy naprawdę się wydarzą.",
    ),
    ChangelogStateOpen => ("Open", "Otwarte"),
    ChangelogStateDone => ("Done", "Gotowe"),
    ChangelogUnanswered => ("You haven't answered. It stays off.", "Brak odpowiedzi. Pozostaje wyłączone."),
    // the release window (upstream WhatsNewWindow)
    WhatsNewInThisRelease => ("In this release", "W tym wydaniu"),
    WhatsNewNeedsYou => ("Needs you", "Czeka na ciebie"),
    WhatsNewWhatChanged => ("What changed", "Co się zmieniło"),
    WhatsNewBeforeThis => ("Before this", "Wcześniej"),
    WhatsNewFullHistory => (
        "The full history lives at /changelog, newest first.",
        "Pełna historia jest na stronie /changelog, od najnowszych.",
    ),
    WhatsNewPickOne => ("Pick anything from the list to read it.", "Wybierz cokolwiek z listy, aby to przeczytać."),
    WhatsNewBack => ("What's new", "Co nowego"),
    WhatsNewLeaves => ("What leaves your server: ", "Co opuszcza twój serwer: "),
    WhatsNewTurnOn => ("Turn it on", "Włącz"),
    WhatsNewNoThanks => ("No thanks", "Nie, dziękuję"),
    WhatsNewStaysOff => ("If you don't answer, it stays off.", "Bez odpowiedzi pozostaje wyłączone."),
    WhatsNewOn => ("On", "Włączone"),
    WhatsNewOff => ("Off", "Wyłączone"),
    WhatsNewSaveFailed => ("Couldn't save. Try again.", "Nie udało się zapisać. Spróbuj ponownie."),
    WhatsNewStaysAsIs => ("Anything you don't answer stays as it is.", "Wszystko bez odpowiedzi zostaje bez zmian."),
    WhatsNewEscHint => ("Press Esc to close.", "Naciśnij Esc, aby zamknąć."),
    WhatsNewSaving => ("Saving…", "Zapisywanie…"),
    WhatsNewDone => ("Done", "Gotowe"),
    WhatsNewOpenFailed => ("Couldn't open what's new.", "Nie udało się otworzyć nowości."),
    WhatsNewChoiceFailed => ("Couldn't save your choice.", "Nie udało się zapisać wyboru."),
}

impl Msg {
    pub fn text(self, locale: Locale) -> &'static str {
        let (en, pl) = self.texts();
        match locale {
            Locale::En => en,
            Locale::Pl => pl,
        }
    }
}

/// A form/inline error: a catalogue message (follows the language) or a server body shown as received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiError {
    Msg(Msg),
    Server(String),
}

impl UiError {
    pub fn text(&self, locale: Locale) -> String {
        match self {
            UiError::Msg(m) => m.text(locale).to_owned(),
            UiError::Server(body) => body.clone(),
        }
    }

    /// The sign-in call's failure: a rejected sign-in (401) is a known user error and is localized; any
    /// other failure keeps the server's message verbatim.
    pub fn sign_in(status: Option<u32>, message: String) -> UiError {
        if status == Some(401) {
            UiError::Msg(Msg::InvalidCredentials)
        } else {
            UiError::Server(message)
        }
    }
}

// ---- messages with arguments (whole sentences per language) -----------------------------------------------

/// The search's heading when the library has no music for `q`.
pub fn not_in_library(locale: Locale, q: &str) -> String {
    match locale {
        Locale::En => format!("“{q}” is not in your library"),
        Locale::Pl => format!("Nie masz „{q}” w bibliotece"),
    }
}

/// The version chip's and the phone sheet's label (upstream `What's new in v1.12.3`).
pub fn whats_new_in(locale: Locale, version: &str) -> String {
    match locale {
        Locale::En => format!("What's new in v{version}"),
        Locale::Pl => format!("Co nowego w v{version}"),
    }
}

/// The version chip's open count (`· 2 open`): what releases asked that the server cannot see done yet.
pub fn whats_new_open(locale: Locale, n: usize) -> String {
    let n = n as u64;
    match (locale, pl_plural(n)) {
        (Locale::En, _) => format!("· {n} open"),
        (Locale::Pl, PlPlural::One) => format!("· {n} otwarta"),
        (Locale::Pl, PlPlural::Few) => format!("· {n} otwarte"),
        (Locale::Pl, PlPlural::Many) => format!("· {n} otwartych"),
    }
}

/// The version chip's accessible name (upstream `useVersionChip` label), with the update and open count it shows.
pub fn whats_new_chip_label(
    locale: Locale,
    version: &str,
    update: Option<&str>,
    open: usize,
) -> String {
    let mut label = whats_new_in(locale, version);
    if let Some(latest) = update {
        label.push_str(&match locale {
            Locale::En => format!(" — update available: v{latest}"),
            Locale::Pl => format!(" — dostępna aktualizacja: v{latest}"),
        });
    }
    if open > 0 {
        let count = whats_new_open(locale, open);
        label.push_str(" — ");
        label.push_str(count.trim_start_matches("· "));
    }
    label
}

/// The version chip's tooltip: the update when there is one.
pub fn whats_new_chip_title(locale: Locale, version: &str, update: Option<&str>) -> String {
    match (locale, update) {
        (Locale::En, Some(latest)) => format!("Update available: v{latest}"),
        (Locale::Pl, Some(latest)) => format!("Dostępna aktualizacja: v{latest}"),
        (_, None) => whats_new_in(locale, version),
    }
}

/// The window's footer link to the decisions still open.
pub fn whats_new_waiting(locale: Locale, n: usize, first_title: &str) -> String {
    let n = n as u64;
    match (locale, pl_plural(n)) {
        (Locale::En, _) if n == 1 => format!("Needs you: {first_title}"),
        (Locale::En, _) => format!("{n} things need you"),
        (Locale::Pl, PlPlural::One) => format!("Czeka na ciebie: {first_title}"),
        (Locale::Pl, PlPlural::Few) => format!("{n} rzeczy czekają na ciebie"),
        (Locale::Pl, PlPlural::Many) => format!("{n} rzeczy czeka na ciebie"),
    }
}

/// An older release's row: its note's author, as received.
pub fn whats_new_older_note(locale: Locale, from: &str) -> String {
    match locale {
        Locale::En => format!(" — a note from {from}"),
        Locale::Pl => format!(" — notatka od: {from}"),
    }
}

/// The "still open" heading.
pub fn changelog_open_heading(locale: Locale, n: usize) -> String {
    let n = n as u64;
    match (locale, pl_plural(n)) {
        (Locale::En, _) if n == 1 => "One thing is still open".to_owned(),
        (Locale::En, _) => format!("{n} things are still open"),
        (Locale::Pl, PlPlural::One) => "Jedna rzecz jest wciąż otwarta".to_owned(),
        (Locale::Pl, PlPlural::Few) => format!("{n} rzeczy są wciąż otwarte"),
        (Locale::Pl, PlPlural::Many) => format!("{n} rzeczy jest wciąż otwartych"),
    }
}

/// Which release an open item comes from (`· from 1.11`).
pub fn changelog_from(locale: Locale, short_version: &str) -> String {
    match locale {
        Locale::En => format!("· from {short_version}"),
        Locale::Pl => format!("· z wersji {short_version}"),
    }
}

/// The heading of a release's note; the author's name as received.
pub fn changelog_note_from(locale: Locale, from: &str) -> String {
    match locale {
        Locale::En => format!("A note from {from}"),
        Locale::Pl => format!("Notatka od: {from}"),
    }
}

/// A choice's recorded answer: said by the listener, or the default recorded when the window was closed.
pub fn changelog_said(locale: Locale, enabled: bool, explicit: bool) -> String {
    match (locale, explicit, enabled) {
        (Locale::En, true, true) => "You said on",
        (Locale::En, true, false) => "You said off",
        (Locale::En, false, true) => "On, unanswered",
        (Locale::En, false, false) => "Off, unanswered",
        (Locale::Pl, true, true) => "Twój wybór: włączone",
        (Locale::Pl, true, false) => "Twój wybór: wyłączone",
        (Locale::Pl, false, true) => "Włączone, bez odpowiedzi",
        (Locale::Pl, false, false) => "Wyłączone, bez odpowiedzi",
    }
    .to_owned()
}

/// A release's date line: `YYYY-MM-DD` as a long date (anything else as received), plus "not read yet" for the
/// newest release the listener has not closed.
pub fn changelog_date_line(locale: Locale, date: &str, unread: bool) -> String {
    let date = long_date(locale, date).unwrap_or_else(|| date.to_owned());
    match (unread, locale) {
        (false, _) => date,
        (true, Locale::En) => format!("{date} · you haven't read it yet"),
        (true, Locale::Pl) => format!("{date} · jeszcze nieprzeczytane"),
    }
}

/// A strict `YYYY-MM-DD` calendar date as `November 1, 2026` / `1 listopada 2026`.
fn long_date(locale: Locale, date: &str) -> Option<String> {
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const PL: [&str; 12] = [
        "stycznia",
        "lutego",
        "marca",
        "kwietnia",
        "maja",
        "czerwca",
        "lipca",
        "sierpnia",
        "września",
        "października",
        "listopada",
        "grudnia",
    ];
    let digits = |s: &str, len: usize| -> Option<u32> {
        (s.len() == len && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let mut parts = date.split('-');
    let (year, month, day) = (
        digits(parts.next()?, 4)?,
        digits(parts.next()?, 2)?,
        digits(parts.next()?, 2)?,
    );
    if parts.next().is_some() || !(1..=12).contains(&month) {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if !(1..=days).contains(&day) {
        return None;
    }
    let m = (month - 1) as usize;
    Some(match locale {
        Locale::En => format!("{} {day}, {year}", EN[m]),
        Locale::Pl => format!("{day} {} {year}", PL[m]),
    })
}

/// The signed-in Soulseek account as slskd reports it (D-306).
pub fn network_signed_in_as(locale: Locale, name: &str) -> String {
    match locale {
        Locale::En => format!("Connected and signed in as {name}"),
        Locale::Pl => format!("Połączono i zalogowano jako {name}"),
    }
}

pub fn listening_as(locale: Locale, name: &str) -> String {
    match locale {
        Locale::En => format!("Listening as {name}"),
        Locale::Pl => format!("Słuchasz jako {name}"),
    }
}

pub fn sign_in_to(locale: Locale, product: &str) -> String {
    match locale {
        Locale::En => format!("Sign in to continue to {product}"),
        Locale::Pl => format!("Zaloguj się, aby przejść do {product}"),
    }
}

pub fn owner_account_intro(locale: Locale, product: &str) -> String {
    match locale {
        Locale::En => format!(
            "This is the owner account for your {product} server. You'll manage users, integrations, and settings from here."
        ),
        Locale::Pl => format!(
            "To konto właściciela Twojego serwera {product}. Stąd zarządzasz użytkownikami, integracjami i ustawieniami."
        ),
    }
}

pub fn scanning_dir(locale: Locale, dir: &str) -> String {
    match locale {
        Locale::En => format!("Scanning {dir}…"),
        Locale::Pl => format!("Skanuję {dir}…"),
    }
}

pub fn scan_failed(locale: Locale, reason: &str) -> String {
    match locale {
        Locale::En => format!("Scan failed: {reason}"),
        Locale::Pl => format!("Skanowanie nie powiodło się: {reason}"),
    }
}

pub fn added_to_queue(locale: Locale, title: &str) -> String {
    match locale {
        Locale::En => format!("Added “{title}” to the queue"),
        Locale::Pl => format!("Dodano „{title}” do kolejki"),
    }
}

/// The queue panel's header: "N tracks in the queue".
pub fn queue_count(locale: Locale, n: usize) -> String {
    let tracks = track_count(locale, n as i64);
    match locale {
        Locale::En => format!("{tracks} in the queue"),
        Locale::Pl => format!("{tracks} w kolejce"),
    }
}

/// What clearing the queue removes (the confirm dialog's message).
pub fn clear_queue_message(locale: Locale, n: usize) -> String {
    match (locale, n) {
        (Locale::En, 1) => "This removes the only track from the queue.".to_owned(),
        (Locale::En, _) => format!("This removes all {n} tracks from the queue."),
        (Locale::Pl, 1) => "Spowoduje to usunięcie jedynego utworu z kolejki.".to_owned(),
        (Locale::Pl, _) => format!("Spowoduje to usunięcie wszystkich {n} utworów z kolejki."),
    }
}

/// A queue row's control labels; the title is shown as tagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueAction {
    Play,
    Pause,
    MoveUp,
    MoveDown,
    Remove,
}

pub fn queue_action(locale: Locale, action: QueueAction, title: &str) -> String {
    match (locale, action) {
        (Locale::En, QueueAction::Play) => format!("Play {title}"),
        (Locale::En, QueueAction::Pause) => format!("Pause {title}"),
        (Locale::En, QueueAction::MoveUp) => format!("Move {title} up"),
        (Locale::En, QueueAction::MoveDown) => format!("Move {title} down"),
        (Locale::En, QueueAction::Remove) => format!("Remove {title} from the queue"),
        (Locale::Pl, QueueAction::Play) => format!("Odtwórz {title}"),
        (Locale::Pl, QueueAction::Pause) => format!("Wstrzymaj {title}"),
        (Locale::Pl, QueueAction::MoveUp) => format!("Przenieś {title} wyżej"),
        (Locale::Pl, QueueAction::MoveDown) => format!("Przenieś {title} niżej"),
        (Locale::Pl, QueueAction::Remove) => format!("Usuń {title} z kolejki"),
    }
}

/// The running sleep timer; `left` is an already formatted countdown.
pub fn sleep_timer_left(locale: Locale, left: &str) -> String {
    match locale {
        Locale::En => format!("Sleep timer: {left} remaining"),
        Locale::Pl => format!("Wyłącznik czasowy: pozostało {left}"),
    }
}

/// A sleep-timer preset: whole hours as hours, anything else in minutes.
pub fn sleep_preset(locale: Locale, mins: u32) -> String {
    let n = u64::from(mins);
    if mins >= 60 && mins.is_multiple_of(60) {
        let h = n / 60;
        match locale {
            Locale::En if h == 1 => "1 hour".to_owned(),
            Locale::En => format!("{h} hours"),
            Locale::Pl => pl_count(h, "godzina", "godziny", "godzin"),
        }
    } else {
        match locale {
            Locale::En if n == 1 => "1 minute".to_owned(),
            Locale::En => format!("{n} minutes"),
            Locale::Pl => pl_count(n, "minuta", "minuty", "minut"),
        }
    }
}

fn pl_count(n: u64, one: &str, few: &str, many: &str) -> String {
    let noun = match pl_plural(n) {
        PlPlural::One => one,
        PlPlural::Few => few,
        PlPlural::Many => many,
    };
    format!("{n} {noun}")
}

/// Polish plural category for a whole count: `One` (1), `Few` (2-4, 22-24, ... but not 12-14), `Many`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlPlural {
    One,
    Few,
    Many,
}

pub fn pl_plural(n: u64) -> PlPlural {
    let (units, tens) = (n % 10, n % 100);
    if n == 1 {
        PlPlural::One
    } else if (2..=4).contains(&units) && !(12..=14).contains(&tens) {
        PlPlural::Few
    } else {
        PlPlural::Many
    }
}

/// The profile counter, e.g. "2 / 5 profiles" (Polish avoids the plural with a label).
/// The approval chip on an artist, album or playlist page, for the kids profile `name`.
pub fn kids_allow_label(locale: Locale, name: &str, allowed: bool) -> String {
    match (locale, allowed) {
        (Locale::En, true) => format!("Allowed for {name}"),
        (Locale::En, false) => format!("Allow for {name}"),
        (Locale::Pl, true) => format!("Dozwolone dla: {name}"),
        (Locale::Pl, false) => format!("Zezwól: {name}"),
    }
}

pub fn profile_count(locale: Locale, count: usize, max: u32) -> String {
    match locale {
        Locale::En => format!("{count} / {max} profiles"),
        Locale::Pl => format!("Profile: {count} / {max}"),
    }
}

/// The typed-name deletion prompt; `name` is the profile's own name, shown as is.
pub fn type_name_to_confirm(locale: Locale, name: &str) -> String {
    match locale {
        Locale::En => format!("Type {name} exactly to confirm"),
        Locale::Pl => format!("Aby potwierdzić, wpisz dokładnie: {name}"),
    }
}

/// An app token's dates; the timestamps are shown as received.
pub fn token_dates(locale: Locale, created: &str, last_used: Option<&str>) -> String {
    match locale {
        Locale::En => format!(
            "Created {created} · Last used {}",
            last_used.unwrap_or("never")
        ),
        Locale::Pl => format!(
            "Utworzono {created} · Ostatnie użycie: {}",
            last_used.unwrap_or("nigdy")
        ),
    }
}

/// A count as the API sends it (`i64`); a negative count never happens and reads as zero.
fn whole(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

/// `en_one` / `en_many` in English, the three Polish forms otherwise (whole phrases, no noun fragments).
fn counted(locale: Locale, n: i64, en: (&str, &str), pl: (&str, &str, &str)) -> String {
    let n = whole(n);
    match locale {
        Locale::En => format!("{n} {}", if n == 1 { en.0 } else { en.1 }),
        Locale::Pl => pl_count(n, pl.0, pl.1, pl.2),
    }
}

/// A complete "N tracks" phrase (whole sentences per locale, no concatenated noun fragments).
pub fn track_count(locale: Locale, n: i64) -> String {
    counted(
        locale,
        n,
        ("track", "tracks"),
        ("utwór", "utwory", "utworów"),
    )
}

/// "N songs" (playlist cards and header; Polish uses the same noun as tracks).
pub fn song_count(locale: Locale, n: i64) -> String {
    counted(locale, n, ("song", "songs"), ("utwór", "utwory", "utworów"))
}

pub fn artist_count(locale: Locale, n: i64) -> String {
    // Masculine-personal noun: with digits both 2-4 and 5+ take the genitive plural.
    counted(
        locale,
        n,
        ("artist", "artists"),
        ("artysta", "artystów", "artystów"),
    )
}

pub fn album_count(locale: Locale, n: i64) -> String {
    counted(
        locale,
        n,
        ("album", "albums"),
        ("album", "albumy", "albumów"),
    )
}

pub fn playlist_count(locale: Locale, n: i64) -> String {
    counted(
        locale,
        n,
        ("playlist", "playlists"),
        ("playlista", "playlisty", "playlist"),
    )
}

/// The pager's position, e.g. "Page 2 of 3".
pub fn page_of(locale: Locale, page: i64, pages: i64) -> String {
    match locale {
        Locale::En => format!("Page {page} of {pages}"),
        Locale::Pl => format!("Strona {page} z {pages}"),
    }
}

/// The items shown, e.g. `1–40 of 120` (or `0 of 0`).
pub fn page_range(locale: Locale, offset: i64, shown: usize, total: i64) -> String {
    let of = match locale {
        Locale::En => "of",
        Locale::Pl => "z",
    };
    if shown == 0 {
        return format!("0 {of} {total}");
    }
    format!("{}–{} {of} {total}", offset + 1, offset + shown as i64)
}

/// A card's play button label; `title` is the item's own name.
pub fn play_named(locale: Locale, title: &str) -> String {
    match locale {
        Locale::En => format!("Play {title}"),
        Locale::Pl => format!("Odtwórz: {title}"),
    }
}

/// The playlist deletion prompt; `name` is the playlist's own name.
pub fn delete_playlist_confirm(locale: Locale, name: &str) -> String {
    match locale {
        Locale::En => {
            format!("Are you sure you want to delete \"{name}\"? This action cannot be undone.")
        }
        Locale::Pl => {
            format!("Czy na pewno chcesz usunąć „{name}”? Tej operacji nie można cofnąć.")
        }
    }
}

/// The toast after adding a track to the playlist called `name` (`added` false: it was already there).
pub fn added_to_playlist(locale: Locale, name: &str, added: bool) -> String {
    match (locale, added) {
        (Locale::En, true) => format!("Added to {name}"),
        (Locale::En, false) => format!("Already in {name}"),
        (Locale::Pl, true) => format!("Dodano do playlisty „{name}”"),
        (Locale::Pl, false) => format!("Ten utwór jest już na playliście „{name}”"),
    }
}

/// The toast after adding an album's tracks to the playlist called `name` in one batch: `added` new
/// ones, `existing` already there (skipped, never added twice), `invalid` the server could not add.
pub fn album_added_to_playlist(
    locale: Locale,
    name: &str,
    added: i64,
    existing: i64,
    invalid: i64,
) -> String {
    let mut parts = vec![match (locale, added > 0, invalid > 0) {
        (_, false, false) if existing == 1 => return added_to_playlist(locale, name, false),
        (Locale::En, false, false) => return format!("All {existing} songs are already in {name}"),
        (Locale::Pl, false, false) => {
            return format!("Wszystkie utwory ({existing}) są już na playliście „{name}”");
        }
        (Locale::En, true, _) => format!("Added {} to {name}", song_count(locale, added)),
        (Locale::Pl, true, _) => {
            format!("Dodano {} do playlisty „{name}”", song_count(locale, added))
        }
        (Locale::En, false, true) => format!("Nothing new added to {name}"),
        (Locale::Pl, false, true) => format!("Nic nowego nie dodano do playlisty „{name}”"),
    }];
    if existing > 0 {
        parts.push(match locale {
            Locale::En if existing == 1 => "1 already there was skipped".to_owned(),
            Locale::En => format!("{existing} already there were skipped"),
            Locale::Pl => format!("pominięto już obecne: {existing}"),
        });
    }
    if invalid > 0 {
        parts.push(match locale {
            Locale::En => format!("{} couldn't be added", song_count(locale, invalid)),
            Locale::Pl => format!("nie udało się dodać: {invalid}"),
        });
    }
    parts.join("; ")
}

/// A playlist's total length: `4 min`, `1 hr 5 min` (legacy `formatTotalDuration`).
pub fn total_duration(locale: Locale, seconds: i64) -> String {
    let (hours, mins) = (seconds / 3600, (seconds % 3600) / 60);
    match locale {
        Locale::En if hours > 0 => format!("{hours} hr {mins} min"),
        Locale::Pl if hours > 0 => format!("{hours} godz. {mins} min"),
        _ => format!("{mins} min"),
    }
}

// ---- radio, mixes and vibe ----------------------------------------------------------------------------------

/// A count written with the locale's digit grouping: `1,234,567` in English (upstream `toLocaleString()`), Polish
/// groups by a no-break space from five digits on (`1234`, `12 345`), as `Intl.NumberFormat("pl")` does.
pub fn grouped(locale: Locale, n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let (sep, min_len) = match locale {
        Locale::En => (',', 4),
        Locale::Pl => ('\u{a0}', 5),
    };
    let mut out = String::new();
    if n < 0 {
        out.push('-');
    }
    for (i, d) in digits.chars().enumerate() {
        if digits.len() >= min_len && i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(d);
    }
    out
}

/// Like [`counted`], with the number grouped ([`grouped`]).
fn counted_grouped(locale: Locale, n: i64, en: (&str, &str), pl: (&str, &str, &str)) -> String {
    let shown = grouped(locale, n);
    let n = whole(n);
    let noun = match locale {
        Locale::En if n == 1 => en.0,
        Locale::En => en.1,
        Locale::Pl => match pl_plural(n) {
            PlPlural::One => pl.0,
            PlPlural::Few => pl.1,
            PlPlural::Many => pl.2,
        },
    };
    format!("{shown} {noun}")
}

/// A station's or mix card's "1,234 tracks" (grouped digits, upstream `plural`).
pub fn track_total(locale: Locale, n: i64) -> String {
    counted_grouped(
        locale,
        n,
        ("track", "tracks"),
        ("utwór", "utwory", "utworów"),
    )
}

/// A disabled mood's tooltip while songs still wait for analysis (upstream `Not analysed yet — N tracks still being
/// analysed`, kept in its own case, D-321).
pub fn mood_not_analysed(locale: Locale, pending: i64) -> String {
    let tracks = track_total(locale, pending);
    match locale {
        Locale::En => format!("Not analysed yet — {tracks} still being analysed"),
        Locale::Pl => format!("Jeszcze nie przeanalizowano — w analizie: {tracks}"),
    }
}

/// A disabled mood's tooltip once analysis is done (upstream `Need at least 8 tracks (have N)`).
pub fn mood_need_more(locale: Locale, have: i64) -> String {
    let have = grouped(locale, have);
    match locale {
        Locale::En => format!("Need at least 8 tracks (have {have})"),
        Locale::Pl => format!("Potrzeba co najmniej 8 utworów (jest {have})"),
    }
}

/// The Mood Mixer's footnote while songs wait for analysis.
pub fn mood_pending_note(locale: Locale, pending: i64) -> String {
    let tracks = track_total(locale, pending);
    match locale {
        Locale::En => {
            format!("Moods not analysed yet for {tracks} — mixes fill in as analysis finishes")
        }
        Locale::Pl => {
            format!(
                "Analiza nastrojów trwa (zostało: {tracks}) — miksy uzupełnią się po jej zakończeniu"
            )
        }
    }
}

/// A mix page's "20 songs" (grouped digits).
pub fn song_total(locale: Locale, n: i64) -> String {
    counted_grouped(locale, n, ("song", "songs"), ("utwór", "utwory", "utworów"))
}

/// A radio section's count of its tiles.
pub fn station_count(locale: Locale, n: i64) -> String {
    counted(
        locale,
        n,
        ("station", "stations"),
        ("stacja", "stacje", "stacji"),
    )
}

pub fn genre_count(locale: Locale, n: i64) -> String {
    counted(
        locale,
        n,
        ("genre", "genres"),
        ("gatunek", "gatunki", "gatunków"),
    )
}

pub fn decade_count(locale: Locale, n: i64) -> String {
    counted(
        locale,
        n,
        ("decade", "decades"),
        ("dekada", "dekady", "dekad"),
    )
}

/// The radio page's header line once the stations are known.
pub fn radio_description(locale: Locale, stations: i64) -> String {
    match locale {
        Locale::En => format!(
            "{}, each an endless shuffle from your own music",
            station_count(locale, stations)
        ),
        Locale::Pl => format!(
            "{} – każda losuje bez końca z Twojej muzyki",
            station_count(locale, stations)
        ),
    }
}

/// A decade station's name: the twentieth century by two digits ("80s", "lata 80."), every other by four.
pub fn decade_name(locale: Locale, decade: i32) -> String {
    let short = (1900..2000).contains(&decade);
    match (locale, short) {
        (Locale::En, true) => format!("{:02}s", decade % 100),
        (Locale::En, false) => format!("{decade}s"),
        (Locale::Pl, true) => format!("lata {:02}.", decade % 100),
        (Locale::Pl, false) => format!("lata {decade}."),
    }
}

/// A station that found no songs; `station` is its (possibly server-given) name.
pub fn station_no_tracks(locale: Locale, station: &str) -> String {
    match locale {
        Locale::En => format!("No tracks for this radio station\n{station}"),
        Locale::Pl => format!("Brak utworów dla tej stacji radiowej\n{station}"),
    }
}

/// A station that found fewer songs than it needs.
pub fn station_too_few(locale: Locale, station: &str, found: usize, needs: usize) -> String {
    match locale {
        Locale::En => format!(
            "Not enough tracks for this radio station\n{station}: found {found}, needs {needs}"
        ),
        Locale::Pl => format!(
            "Za mało utworów dla tej stacji radiowej\n{station}: znaleziono {found}, potrzeba {needs}"
        ),
    }
}

/// Which sound-feature step the server is still building (upstream `describeSoundRebuild`'s steps).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebuildStep {
    Vectors,
    Moods,
    Map,
}

/// Upstream `describeSoundRebuild`: one plain line, e.g. "Scoring moods: 1 of 2 songs."
pub fn sound_rebuild_line(locale: Locale, step: RebuildStep, done: i64, total: i64) -> String {
    let (d, t) = (grouped(locale, done), grouped(locale, total));
    match locale {
        Locale::En => {
            let what = match step {
                RebuildStep::Vectors => "Building sound vectors",
                RebuildStep::Moods => "Scoring moods",
                RebuildStep::Map => "Laying out the map",
            };
            format!("{what}: {d} of {t} songs.")
        }
        Locale::Pl => {
            let what = match step {
                RebuildStep::Vectors => "Budowanie wektorów brzmienia",
                RebuildStep::Moods => "Ocenianie nastrojów",
                RebuildStep::Map => "Układanie mapy",
            };
            // "z N" takes the genitive: singular for exactly one, plural otherwise.
            let noun = if whole(total) == 1 {
                "utworu"
            } else {
                "utworów"
            };
            format!("{what}: {d} z {t} {noun}.")
        }
    }
}

/// The vibe page's wait while the sound features are built; `line` is a [`sound_rebuild_line`].
pub fn map_rebuild_note(locale: Locale, line: &str) -> String {
    match locale {
        Locale::En => format!(
            "{line} The map appears when they are done; playback and your library work as usual."
        ),
        Locale::Pl => format!(
            "{line} Mapa pojawi się po ich zakończeniu; odtwarzanie i biblioteka działają normalnie."
        ),
    }
}

/// The note under "By Mood" while the sound features are built; `line` is a [`sound_rebuild_line`].
pub fn mood_stations_note(locale: Locale, line: &str) -> String {
    match locale {
        Locale::En => format!("Mood stations fill in as your sound features are built. {line}"),
        Locale::Pl => {
            format!("Stacje nastrojów pojawiają się w miarę budowania cech brzmienia. {line}")
        }
    }
}

/// A mix's total length (upstream `formatTotalDuration`: whole minutes, halves up, at least one).
pub fn mix_duration(locale: Locale, seconds: i64) -> String {
    let total = ((seconds.max(0) + 30) / 60).max(1);
    let (hours, mins) = (total / 60, total % 60);
    let hr = match locale {
        Locale::En => "hr",
        Locale::Pl => "godz.",
    };
    match (hours, mins) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} {hr}"),
        (h, m) => format!("{h} {hr} {m} min"),
    }
}

/// A mix that could not be saved; `reason` is the server's message as received.
pub fn mix_save_failed(locale: Locale, reason: &str) -> String {
    match locale {
        Locale::En => format!("Failed to save mix as playlist: {reason}"),
        Locale::Pl => format!("Nie udało się zapisać miksu jako playlisty: {reason}"),
    }
}

/// A mix's lower-case play button labels (upstream aria-labels); `name` is the mix's own name.
pub fn play_mix(locale: Locale, name: &str, shuffle: bool) -> String {
    match (locale, shuffle) {
        (Locale::En, false) => format!("play {name}"),
        (Locale::En, true) => format!("shuffle play {name}"),
        (Locale::Pl, false) => format!("odtwórz: {name}"),
        (Locale::Pl, true) => format!("odtwarzaj losowo: {name}"),
    }
}

/// An album's disc header (upstream `Disc N -- subtitle`); `subtitle` is the tag text as received.
pub fn disc_label(locale: Locale, disc: i32, subtitle: Option<&str>) -> String {
    let label = match locale {
        Locale::En => format!("Disc {disc}"),
        Locale::Pl => format!("Płyta {disc}"),
    };
    match subtitle {
        Some(subtitle) => format!("{label} — {subtitle}"),
        None => label,
    }
}

/// The album hero's facts after the artist: `2004 • 6 songs, 2 min` (each part only when known, the length only
/// after a nonzero song count).
pub fn album_facts(locale: Locale, year: Option<i32>, songs: i64, seconds: i64) -> String {
    let count = (songs > 0).then(|| {
        let songs = song_count(locale, songs);
        if seconds > 0 {
            format!("{songs}, {}", total_duration(locale, seconds))
        } else {
            songs
        }
    });
    dot_joined(year, count)
}

/// `year • rest`, either part only when present.
fn dot_joined(year: Option<i32>, rest: Option<String>) -> String {
    let parts: Vec<String> = year
        .map(|y| y.to_string())
        .into_iter()
        .chain(rest)
        .collect();
    parts.join(" • ")
}

/// A discography card's subtitle: `2004 • 6 tracks` (upstream `[year, plural(trackCount, "track")]`).
/// An album card's line for an album the library lacks: year and kind (`Album`, `EP`).
pub fn missing_album_line(year: Option<i32>, kind: &str) -> String {
    dot_joined(year, Some(kind.to_owned()))
}

pub fn album_card_line(locale: Locale, year: Option<i32>, tracks: i64) -> String {
    dot_joined(year, (tracks > 0).then(|| track_count(locale, tracks)))
}

/// Where a grab's downloads are: queued (none followed), downloading, or all settled.
pub fn grab_progress(locale: Locale, files: u32, done: u32, failed: u32, pending: u32) -> String {
    let total = done + failed + pending;
    match (locale, total, pending, failed) {
        (Locale::En, 0, ..) => format!("Queued: {files} files"),
        (Locale::Pl, 0, ..) => format!("W kolejce: {files} plików"),
        (Locale::En, _, 1.., _) => format!("Downloading: {done}/{total}"),
        (Locale::Pl, _, 1.., _) => format!("Pobieranie: {done}/{total}"),
        (Locale::En, _, _, 0) => format!("Downloaded: {done}/{total}"),
        (Locale::Pl, _, _, 0) => format!("Pobrano: {done}/{total}"),
        (Locale::En, ..) => format!("Downloaded: {done}/{total}, failed: {failed}"),
        (Locale::Pl, ..) => format!("Pobrano: {done}/{total}, nieudane: {failed}"),
    }
}

/// A row's "add to queue" label; `title` is the track's own title.
pub fn add_named_to_queue(locale: Locale, title: &str) -> String {
    match locale {
        Locale::En => format!("Add {title} to queue"),
        Locale::Pl => format!("Dodaj „{title}” do kolejki"),
    }
}

/// The vibe search's summary: how many map tracks match the typed `query` (shown as typed).
pub fn vibe_name_matches(locale: Locale, count: usize, query: &str) -> String {
    let n = count as u64;
    match locale {
        Locale::En if n == 0 => format!("no tracks named \"{query}\" on the map"),
        Locale::En if n == 1 => "1 match on the map".to_owned(),
        Locale::En => format!("{n} matches on the map"),
        Locale::Pl if n == 0 => format!("brak utworów o nazwie „{query}” na mapie"),
        Locale::Pl => format!(
            "{} na mapie",
            pl_count(n, "trafienie", "trafienia", "trafień")
        ),
    }
}

/// A failed sound search; `reason` is the server's message as received.
pub fn sound_search_failed(locale: Locale, reason: &str) -> String {
    match locale {
        Locale::En => format!("Sound search: {reason}"),
        Locale::Pl => format!("Wyszukiwanie po brzmieniu: {reason}"),
    }
}

/// The open track's matches heading.
pub fn similar_tracks(locale: Locale, n: usize) -> String {
    let n = n as u64;
    match locale {
        Locale::En if n == 1 => "1 similar track".to_owned(),
        Locale::En => format!("{n} similar tracks"),
        Locale::Pl => pl_count(n, "podobny utwór", "podobne utwory", "podobnych utworów"),
    }
}

/// "Match Vibe" replaced the queue: the source plus `n` matches.
/// A similar artist's card line (upstream `SimilarArtists`): "3 albums in library · 87% match", "Artist · 87% match".
pub fn similar_artist_line(locale: Locale, owned_albums: i64, weight: Option<f64>) -> String {
    let library = if owned_albums > 0 {
        match locale {
            Locale::En => format!("{} in library", album_count(locale, owned_albums)),
            Locale::Pl => format!("{} w bibliotece", album_count(locale, owned_albums)),
        }
    } else {
        match locale {
            Locale::En => "Artist".to_owned(),
            Locale::Pl => "Wykonawca".to_owned(),
        }
    };
    match weight.filter(|w| *w > 0.0) {
        Some(w) => match locale {
            Locale::En => format!("{library} · {}% match", (w * 100.0).round() as i64),
            Locale::Pl => format!("{library} · {}% zgodności", (w * 100.0).round() as i64),
        },
        None => library,
    }
}

/// Upstream stats `hoursValue`: one decimal under ten hours (but above zero), else whole and grouped.
pub fn stats_hours_value(locale: Locale, seconds: i64) -> String {
    let h = seconds as f64 / 3600.0;
    if h > 0.0 && h < 10.0 {
        let s = format!("{h:.1}");
        return match locale {
            Locale::En => s,
            Locale::Pl => s.replace('.', ","),
        };
    }
    grouped(locale, h.round() as i64)
}

/// The Overview headline: "about 1.3 hours of music · last 30 days".
pub fn stats_headline(locale: Locale, seconds: i64, period: &str) -> String {
    let hours = stats_hours_value(locale, seconds);
    let window = match (locale, period) {
        (Locale::En, "30d") => " · last 30 days",
        (Locale::En, "12mo") => " · last 12 months",
        (Locale::Pl, "30d") => " · ostatnie 30 dni",
        (Locale::Pl, "12mo") => " · ostatnie 12 miesięcy",
        _ => "",
    };
    match locale {
        Locale::En => format!("About {hours} hours of music{window}"),
        Locale::Pl => format!("Około {hours} godz. muzyki{window}"),
    }
}

/// Upstream `whenLabel`: "Thursday 9pm" / "czwartek 21:00" (weekday 0 = Sunday).
pub fn stats_when(locale: Locale, weekday: i32, hour: i32) -> String {
    const EN: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const PL: [&str; 7] = [
        "Niedziela",
        "Poniedziałek",
        "Wtorek",
        "Środa",
        "Czwartek",
        "Piątek",
        "Sobota",
    ];
    let day = weekday.rem_euclid(7) as usize;
    match locale {
        Locale::En => format!("{} {}", EN[day], stats_hour(locale, hour)),
        Locale::Pl => format!("{} {}", PL[day], stats_hour(locale, hour)),
    }
}

/// [`stats_when`] inside a sentence: Polish weekday names are not capitalised there ("…: poniedziałek 8:00").
pub fn stats_when_inline(locale: Locale, weekday: i32, hour: i32) -> String {
    const PL: [&str; 7] = [
        "niedziela",
        "poniedziałek",
        "wtorek",
        "środa",
        "czwartek",
        "piątek",
        "sobota",
    ];
    match locale {
        Locale::En => stats_when(locale, weekday, hour),
        Locale::Pl => format!(
            "{} {}",
            PL[weekday.rem_euclid(7) as usize],
            stats_hour(locale, hour)
        ),
    }
}

/// Upstream `hourLabel`: "9pm"; Polish uses the 24-hour clock ("21:00").
pub fn stats_hour(locale: Locale, hour: i32) -> String {
    let hour = hour.rem_euclid(24);
    match locale {
        Locale::En => {
            let h = if hour % 12 == 0 { 12 } else { hour % 12 };
            format!("{h}{}", if hour < 12 { "am" } else { "pm" })
        }
        Locale::Pl => format!("{hour}:00"),
    }
}

/// "10 tracks" + "make up half your plays" (upstream concentration fact).
pub fn stats_half_value(locale: Locale, n: i64) -> String {
    track_count(locale, n)
}

pub fn stats_half_note(locale: Locale, n: i64) -> String {
    match locale {
        Locale::En if n == 1 => "Makes up half your plays".to_owned(),
        Locale::En => "Make up half your plays".to_owned(),
        Locale::Pl => "To połowa twoich odtworzeń".to_owned(),
    }
}

/// Upstream `PlayCore`: "play these 10" / "play the top 100" (the server caps a slice at 100).
pub fn stats_play_core(locale: Locale, count: i64) -> String {
    let will = count.min(100);
    match (locale, will < count) {
        (Locale::En, true) => format!("Play the top {will}"),
        (Locale::En, false) => format!("Play these {will}"),
        (Locale::Pl, true) => format!("Odtwórz pierwsze {will}"),
        (Locale::Pl, false) => format!("Odtwórz te {will}"),
    }
}

/// "since November 2026" over the period picker (all time only); from an RFC 3339 timestamp.
pub fn stats_since(locale: Locale, iso: &str) -> Option<String> {
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const PL: [&str; 12] = [
        "styczeń",
        "luty",
        "marzec",
        "kwiecień",
        "maj",
        "czerwiec",
        "lipiec",
        "sierpień",
        "wrzesień",
        "październik",
        "listopad",
        "grudzień",
    ];
    let year = iso.get(0..4)?.parse::<i32>().ok()?;
    let month = iso
        .get(5..7)?
        .parse::<usize>()
        .ok()
        .filter(|m| (1..=12).contains(m))?;
    Some(match locale {
        Locale::En => format!("Since {} {year}", EN[month - 1]),
        Locale::Pl => format!("Od: {} {year}", PL[month - 1]),
    })
}

/// "887 tracks never played".
pub fn stats_never_played(locale: Locale, n: i64) -> String {
    let count = counted_grouped(
        locale,
        n,
        ("track", "tracks"),
        ("utwór", "utwory", "utworów"),
    );
    match locale {
        Locale::En => format!("{count} never played"),
        Locale::Pl if n == 1 => format!("{count} nigdy nieodtworzony"),
        Locale::Pl => format!("{count} nigdy nieodtworzonych"),
    }
}

/// "19 of 906" under a coverage figure.
pub fn stats_part_of(locale: Locale, part: i64, whole: i64) -> String {
    let (p, w) = (grouped(locale, part), grouped(locale, whole));
    match locale {
        Locale::En => format!("{p} of {w}"),
        Locale::Pl => format!("{p} z {w}"),
    }
}

/// Upstream `Decades` caption: "most albums: 00s · least played: 80s".
pub fn stats_decades_line(locale: Locale, most: i32, coldest: Option<i32>) -> String {
    let short = |d: i32| format!("{:02}s", d.rem_euclid(100));
    let short_pl = |d: i32| format!("lata {:02}.", d.rem_euclid(100));
    match (locale, coldest) {
        (Locale::En, Some(c)) => {
            format!("Most albums: {} · least played: {}", short(most), short(c))
        }
        (Locale::En, None) => format!("Most albums: {}", short(most)),
        (Locale::Pl, Some(c)) => format!(
            "Najwięcej albumów: {} · najmniej grane: {}",
            short_pl(most),
            short_pl(c)
        ),
        (Locale::Pl, None) => format!("Najwięcej albumów: {}", short_pl(most)),
    }
}

/// A decade disc's tooltip: "1990s: 3 of 7 albums played".
pub fn stats_decade_title(locale: Locale, decade: i32, heard: i64, albums: i64) -> String {
    match locale {
        Locale::En => format!(
            "{decade}s: {heard} of {} played",
            album_count(locale, albums)
        ),
        Locale::Pl => format!(
            "Lata {decade}.: odtworzono {heard} z {}",
            album_count(locale, albums)
        ),
    }
}

/// Upstream `SourceSplit` when one source has 97 % or more: "all plays from library".
pub fn stats_all_from(locale: Locale, source: &str) -> String {
    match locale {
        Locale::En => format!("All plays from {source}"),
        Locale::Pl => format!("Wszystkie odtworzenia: {source}"),
    }
}

/// Upstream `SpokenWord` lines: "2.5 hours of podcasts", "1 subscription · 3 episodes finished", "49 unplayed episodes".
pub fn stats_spoken_unit(locale: Locale, podcasts: bool) -> &'static str {
    match (locale, podcasts) {
        (Locale::En, true) => "hours of podcasts",
        (Locale::En, false) => "hours of audiobooks",
        (Locale::Pl, true) => "godz. podcastów",
        (Locale::Pl, false) => "godz. audiobooków",
    }
}

pub fn stats_podcast_lines(
    locale: Locale,
    subscriptions: i64,
    finished: i64,
    backlog: i64,
) -> Vec<String> {
    let mut first = Vec::new();
    if subscriptions > 0 {
        first.push(counted(
            locale,
            subscriptions,
            ("subscription", "subscriptions"),
            ("subskrypcja", "subskrypcje", "subskrypcji"),
        ));
    }
    if finished > 0 {
        let episodes = counted(
            locale,
            finished,
            ("episode", "episodes"),
            ("odcinek", "odcinki", "odcinków"),
        );
        first.push(match locale {
            Locale::En => format!("{episodes} finished"),
            Locale::Pl => format!("ukończone: {episodes}"),
        });
    }
    let mut lines = Vec::new();
    if !first.is_empty() {
        lines.push(first.join(" · "));
    }
    if backlog > 0 {
        let episodes = counted_grouped(
            locale,
            backlog,
            ("episode", "episodes"),
            ("odcinek", "odcinki", "odcinków"),
        );
        lines.push(match locale {
            Locale::En => format!(
                "{} unplayed {}",
                grouped(locale, backlog),
                if backlog == 1 { "episode" } else { "episodes" }
            ),
            Locale::Pl => format!("nieodsłuchane: {episodes}"),
        });
    }
    lines
}

pub fn stats_audiobook_lines(
    locale: Locale,
    finished: i64,
    in_progress: i64,
    set_aside: i64,
    current: Option<(&str, f64)>,
    author: Option<&str>,
) -> Vec<String> {
    let mut first = Vec::new();
    let say = |en: String, pl: String| match locale {
        Locale::En => en,
        Locale::Pl => pl,
    };
    if finished > 0 {
        first.push(say(
            format!("{finished} finished"),
            format!("ukończone: {finished}"),
        ));
    }
    if in_progress > 0 {
        first.push(say(
            format!("{in_progress} in progress"),
            format!("w trakcie: {in_progress}"),
        ));
    }
    if set_aside > 0 {
        first.push(say(
            format!("{set_aside} untouched 90+ days"),
            format!("nieruszane 90+ dni: {set_aside}"),
        ));
    }
    let mut lines = Vec::new();
    if !first.is_empty() {
        lines.push(first.join(" · "));
    }
    if let Some((title, percent)) = current {
        let p = (percent * 100.0).round() as i64;
        lines.push(say(
            format!("Current: {title} · {p}%"),
            format!("Teraz: {title} · {p}%"),
        ));
    }
    if let Some(name) = author {
        lines.push(say(
            format!("Top author: {name}"),
            format!("Najczęściej: {name}"),
        ));
    }
    lines
}

/// The listening clock's claim: "Busiest hour: Monday 8am".
pub fn stats_busiest(locale: Locale, weekday: i32, hour: i32) -> String {
    let when = stats_when_inline(locale, weekday, hour);
    match locale {
        Locale::En => format!("Busiest hour: {when}"),
        Locale::Pl => format!("Najwięcej słuchasz: {when}"),
    }
}

/// A clock row label, Monday-first rows (weekday 0 = Sunday).
pub fn stats_weekday_short(locale: Locale, weekday: i32) -> &'static str {
    const EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const PL: [&str; 7] = ["Nd", "Pn", "Wt", "Śr", "Cz", "Pt", "So"];
    let d = weekday.rem_euclid(7) as usize;
    match locale {
        Locale::En => EN[d],
        Locale::Pl => PL[d],
    }
}

/// "3 plays" (grouped).
pub fn stats_plays(locale: Locale, n: i64) -> String {
    counted_grouped(
        locale,
        n,
        ("play", "plays"),
        ("odtworzenie", "odtworzenia", "odtworzeń"),
    )
}

/// A clock cell's label: "Monday 8am: 3 plays" / "Monday 8am: no plays".
pub fn stats_cell_label(locale: Locale, weekday: i32, hour: i32, n: i64) -> String {
    let when = stats_when_inline(locale, weekday, hour);
    if n == 0 {
        match locale {
            Locale::En => format!("{when}: no plays"),
            Locale::Pl => format!("{when}: brak odtworzeń"),
        }
    } else {
        format!("{when}: {}", stats_plays(locale, n))
    }
}

/// The clock caption under the grid: "3 plays · 15.8% of all plays · busiest · click for tracks".
pub fn stats_clock_caption(locale: Locale, n: i64, total: i64, peak: bool, opened: bool) -> String {
    if n == 0 {
        return Msg::StatsNoPlays.text(locale).to_owned();
    }
    let share = if total > 0 {
        n as f64 / total as f64 * 100.0
    } else {
        0.0
    };
    let share = match locale {
        Locale::En => format!("{share:.1}% of all plays"),
        Locale::Pl => format!(
            "{}% wszystkich odtworzeń",
            format!("{share:.1}").replace('.', ",")
        ),
    };
    let mut parts = vec![stats_plays(locale, n), share];
    if peak && !opened {
        parts.push(match locale {
            Locale::En => "busiest".to_owned(),
            Locale::Pl => "najwięcej".to_owned(),
        });
    }
    parts.push(match (locale, opened) {
        (Locale::En, false) => "click for tracks".to_owned(),
        (Locale::En, true) => "click again to close".to_owned(),
        (Locale::Pl, false) => "kliknij, by zobaczyć utwory".to_owned(),
        (Locale::Pl, true) => "kliknij ponownie, by zamknąć".to_owned(),
    });
    parts.join(" · ")
}

/// Upstream `PlayCountLine`: "45th play" / "45. odtworzenie".
pub fn stats_nth_play(locale: Locale, n: i64) -> String {
    match locale {
        Locale::En => {
            let suffix = match (n % 100, n % 10) {
                (11..=13, _) => "th",
                (_, 1) => "st",
                (_, 2) => "nd",
                (_, 3) => "rd",
                _ => "th",
            };
            format!("{n}{suffix} play")
        }
        Locale::Pl => format!("{n}. odtworzenie"),
    }
}

/// Play-history cleanup (upstream `FalseStarts`) phrases.
pub fn false_records_line(
    locale: Locale,
    rows: usize,
    listens: usize,
    duplicates: usize,
) -> String {
    let (r, l, d) = (
        grouped(locale, rows as i64),
        stats_plays(locale, listens as i64),
        grouped(locale, duplicates as i64),
    );
    match locale {
        Locale::En => format!(
            "{r} records for {l} · {d} {} written mid-track · merging changes no play counts",
            if duplicates == 1 {
                "is a duplicate"
            } else {
                "are duplicates"
            }
        ),
        Locale::Pl => format!(
            "{r} wpisów dla: {l} · duplikaty zapisane w trakcie utworu: {d} · scalenie nie zmienia liczby odtworzeń"
        ),
    }
}

pub fn false_merge(locale: Locale, n: usize) -> String {
    let n = n as i64;
    match locale {
        Locale::En => format!(
            "Merge {} {}",
            grouped(locale, n),
            if n == 1 { "duplicate" } else { "duplicates" }
        ),
        Locale::Pl => format!("Scal duplikaty ({})", grouped(locale, n)),
    }
}

pub fn false_merged(locale: Locale, n: i64) -> String {
    match locale {
        Locale::En => format!(
            "Merged {} {}",
            grouped(locale, n),
            if n == 1 { "duplicate" } else { "duplicates" }
        ),
        Locale::Pl => format!("Scalono duplikaty: {}", grouped(locale, n)),
    }
}

pub fn false_removed(locale: Locale, records: i64, tracks: i64) -> String {
    match locale {
        Locale::En => format!(
            "Removed {} {} from {}",
            grouped(locale, records),
            if records == 1 { "record" } else { "records" },
            track_count(locale, tracks)
        ),
        Locale::Pl => format!(
            "Usunięto wpisy: {} (utwory: {tracks})",
            grouped(locale, records)
        ),
    }
}

pub fn false_ignored(locale: Locale, n: i64) -> String {
    match locale {
        Locale::En => format!("Ignored {}", track_count(locale, n)),
        Locale::Pl => format!("Zignorowano utwory: {n}"),
    }
}

pub fn false_show_ignored(locale: Locale, n: usize) -> String {
    match locale {
        Locale::En => format!("Show {n} ignored"),
        Locale::Pl => format!("Pokaż zignorowane ({n})"),
    }
}

pub fn false_ignored_count(locale: Locale, n: usize) -> String {
    match locale {
        Locale::En => format!("{n} ignored"),
        Locale::Pl => format!("Zignorowane: {n}"),
    }
}

pub fn false_select_all(locale: Locale, n: usize) -> String {
    match locale {
        Locale::En => format!("Select all {}", grouped(locale, n as i64)),
        Locale::Pl => format!("Zaznacz wszystkie ({})", grouped(locale, n as i64)),
    }
}

pub fn false_selection(locale: Locale, picked: usize, plays: usize) -> String {
    match locale {
        Locale::En => format!(
            "{picked} selected · {} to remove",
            stats_plays(locale, plays as i64)
        ),
        Locale::Pl => format!(
            "Zaznaczone: {picked} · do usunięcia: {}",
            stats_plays(locale, plays as i64)
        ),
    }
}

pub fn false_tracks_found(locale: Locale, n: usize) -> String {
    match locale {
        Locale::En => format!("{} with skipped plays", track_count(locale, n as i64)),
        Locale::Pl => format!("Utwory z pominiętymi odtworzeniami: {n}"),
    }
}

pub fn false_remove_button(locale: Locale, tracks: usize, armed_plays: Option<usize>) -> String {
    match (locale, armed_plays) {
        (Locale::En, Some(p)) => format!("Delete {}?", stats_plays(locale, p as i64)),
        (Locale::En, None) => format!(
            "Remove skipped plays ({})",
            track_count(locale, tracks as i64)
        ),
        (Locale::Pl, Some(p)) => format!("Usunąć {}?", stats_plays(locale, p as i64)),
        (Locale::Pl, None) => format!("Usuń pominięte odtworzenia (utwory: {tracks})"),
    }
}

pub fn false_page(locale: Locale, from: usize, to: usize, of: usize) -> String {
    match locale {
        Locale::En => format!("{from}–{to} of {of}"),
        Locale::Pl => format!("{from}–{to} z {of}"),
    }
}

/// "3 skipped · 5 plays · 2 confirmed".
pub fn false_counts(
    locale: Locale,
    skipped: usize,
    listens: usize,
    heard: usize,
) -> (String, String) {
    let first = match locale {
        Locale::En => format!("{} skipped", grouped(locale, skipped as i64)),
        Locale::Pl => format!("pominięte: {}", grouped(locale, skipped as i64)),
    };
    let mut rest = format!(" · {}", stats_plays(locale, listens as i64));
    if heard > 0 {
        rest.push_str(&match locale {
            Locale::En => format!(" · {heard} confirmed"),
            Locale::Pl => format!(" · potwierdzone: {heard}"),
        });
    }
    (first, rest)
}

/// The track's counting rule: "3:12 long · too short to count", "shortest 0:04 · counts after 1:36".
pub fn false_rule(
    locale: Locale,
    duration: i32,
    required: Option<f64>,
    shortest: Option<f64>,
) -> String {
    let clock = |s: f64| {
        let t = s.round() as i64;
        format!("{}:{:02}", t / 60, t % 60)
    };
    match (locale, required, shortest) {
        (Locale::En, None, _) => {
            format!("{} long · too short to count", clock(f64::from(duration)))
        }
        (Locale::En, Some(r), None) => format!("Counts after {}", clock(r)),
        (Locale::En, Some(r), Some(s)) => {
            format!("Shortest {} · counts after {}", clock(s), clock(r))
        }
        (Locale::Pl, None, _) => format!(
            "Długość {} · za krótki, by się liczył",
            clock(f64::from(duration))
        ),
        (Locale::Pl, Some(r), None) => format!("Liczy się po {}", clock(r)),
        (Locale::Pl, Some(r), Some(s)) => {
            format!("Najkrótsze {} · liczy się po {}", clock(s), clock(r))
        }
    }
}

pub fn caches_cleared(locale: Locale, n: u64) -> String {
    match (locale, n) {
        (Locale::En, 0) => "No cache entries to clear".to_owned(),
        (Locale::En, n) => format!(
            "Cleared {} cache {}",
            grouped(locale, n as i64),
            if n == 1 { "entry" } else { "entries" }
        ),
        (Locale::Pl, 0) => "Pamięć podręczna była pusta".to_owned(),
        (Locale::Pl, n) => format!(
            "Wyczyszczono wpisy pamięci podręcznej: {}",
            grouped(locale, n as i64)
        ),
    }
}

pub fn unreadable_count(locale: Locale, n: usize) -> String {
    match locale {
        Locale::En => format!("{n} {}", if n == 1 { "file" } else { "files" }),
        Locale::Pl => format!("Pliki: {n}"),
    }
}

/// The delete dialog's sentence: what leaves the library.
pub fn delete_body(locale: Locale, song: bool, title: &str) -> String {
    match (locale, song) {
        (Locale::En, true) => format!(
            "\u{201c}{title}\u{201d} leaves the library, with its plays, likes and playlist places unless another copy of it stays."
        ),
        (Locale::En, false) => format!(
            "\u{201c}{title}\u{201d} leaves the library with all its songs, their plays, likes and playlist places unless another copy stays."
        ),
        (Locale::Pl, true) => format!(
            "\u{201e}{title}\u{201d} zniknie z biblioteki razem z odtworzeniami, polubieniami i miejscami na playlistach, chyba że zostaje inna kopia."
        ),
        (Locale::Pl, false) => format!(
            "\u{201e}{title}\u{201d} zniknie z biblioteki ze wszystkimi utworami, ich odtworzeniami, polubieniami i miejscami na playlistach, chyba że zostaje inna kopia."
        ),
    }
}

pub fn deleted_item(locale: Locale, title: &str) -> String {
    match locale {
        Locale::En => format!("Deleted \u{201c}{title}\u{201d}"),
        Locale::Pl => format!("Usunięto \u{201e}{title}\u{201d}"),
    }
}

pub fn delete_queued(locale: Locale, title: &str) -> String {
    match locale {
        Locale::En => {
            format!("\u{201c}{title}\u{201d} is deleted after the library scan in progress")
        }
        Locale::Pl => {
            format!("\u{201e}{title}\u{201d} zostanie usunięty po trwającym skanowaniu biblioteki")
        }
    }
}

/// "100% complete".
pub fn percent_complete(locale: Locale, n: u32) -> String {
    match locale {
        Locale::En => format!("{n}% complete"),
        Locale::Pl => format!("Ukończono {n}%"),
    }
}

/// The tagged value under an edited box: "Original: …".
pub fn meta_original(locale: Locale, value: &str) -> String {
    match locale {
        Locale::En => format!("Original: {value}"),
        Locale::Pl => format!("Oryginał: {value}"),
    }
}

/// "3 of 12 in queue" (upstream `NowPlayingTab`).
pub fn queue_place(locale: Locale, n: usize, of: usize) -> String {
    match locale {
        Locale::En => format!("{n} of {of} in queue"),
        Locale::Pl => format!("{n} z {of} w kolejce"),
    }
}

/// Blend's play button: "Play result (n)".
pub fn play_blend(locale: Locale, n: usize) -> String {
    match locale {
        Locale::En => format!("Play result ({n})"),
        Locale::Pl => format!("Odtwórz wynik ({n})"),
    }
}

/// A song path started: `n` tracks from start to end.
pub fn song_path_queued(locale: Locale, n: usize) -> String {
    let n = n as u64;
    match locale {
        Locale::En => format!("Song path: {n} tracks queued"),
        Locale::Pl => format!(
            "Ścieżka: w kolejce {}",
            pl_count(n, "utwór", "utwory", "utworów")
        ),
    }
}

pub fn vibe_queued(locale: Locale, n: usize) -> String {
    let n = n as u64;
    match locale {
        Locale::En if n == 1 => "Playing this vibe: 1 matching track queued".to_owned(),
        Locale::En => format!("Playing this vibe: {n} matching tracks queued"),
        Locale::Pl => format!(
            "Odtwarzanie w tym klimacie: w kolejce {}",
            pl_count(n, "pasujący utwór", "pasujące utwory", "pasujących utworów")
        ),
    }
}

// ---- podcasts -----------------------------------------------------------------------------------------------

/// A show refresh's result, from the server's typed `newEpisodesCount`.
pub fn found_new_episodes(locale: Locale, n: i64) -> String {
    let n = whole(n);
    match locale {
        Locale::En if n == 0 => "No new episodes found".to_owned(),
        Locale::En if n == 1 => "Found 1 new episode".to_owned(),
        Locale::En => format!("Found {n} new episodes"),
        Locale::Pl if n == 0 => "Nie znaleziono nowych odcinków".to_owned(),
        Locale::Pl => format!(
            "Znaleziono {}",
            pl_count(n, "nowy odcinek", "nowe odcinki", "nowych odcinków")
        ),
    }
}

/// "Check every show" queued `n` shows (the server's typed `queued`).
pub fn queued_podcasts(locale: Locale, n: i64) -> String {
    let n = whole(n);
    match locale {
        Locale::En if n == 1 => "Queued 1 podcast for refresh".to_owned(),
        Locale::En => format!("Queued {n} podcasts for refresh"),
        Locale::Pl => format!(
            "Do odświeżenia w kolejce: {}",
            pl_count(n, "podcast", "podcasty", "podcastów")
        ),
    }
}

/// How many AI-labelled items a section leaves out (the pill hides them).
pub fn ai_hidden_items(locale: Locale, n: usize) -> String {
    let n = n as u64;
    match locale {
        Locale::En if n == 1 => "1 AI-labelled item hidden".to_owned(),
        Locale::En => format!("{n} AI-labelled items hidden"),
        Locale::Pl => format!(
            "Ukryto {}",
            pl_count(
                n,
                "pozycję oznaczoną jako AI",
                "pozycje oznaczone jako AI",
                "pozycji oznaczonych jako AI"
            )
        ),
    }
}

/// How far an episode was played, in whole percent.
pub fn percent_played(locale: Locale, percent: i64) -> String {
    match locale {
        Locale::En => format!("{percent}% played"),
        Locale::Pl => format!("odsłuchano {percent}%"),
    }
}

/// A for-you row's reason; `categories` are the category names as received.
pub fn because_you_listen(locale: Locale, categories: &str) -> String {
    match locale {
        Locale::En => format!("Because you listen to {categories}"),
        Locale::Pl => format!("Bo słuchasz: {categories}"),
    }
}

/// "Check every show" failed; `reason` is the server's message as received.
pub fn refresh_podcasts_failed(locale: Locale, reason: &str) -> String {
    match locale {
        Locale::En => format!("Couldn't refresh your podcasts: {reason}"),
        Locale::Pl => format!("Nie udało się odświeżyć podcastów: {reason}"),
    }
}

/// A file size for the Soulseek page: whole bytes below 1 KB, else one decimal in KB/MB/GB
/// (decimal units, the locale's decimal separator).
pub fn file_size(locale: Locale, bytes: u64) -> String {
    let (value, unit) = match bytes {
        b if b < 1_000 => return format!("{b} B"),
        b if b < 1_000_000 => (b as f64 / 1e3, "KB"),
        b if b < 1_000_000_000 => (b as f64 / 1e6, "MB"),
        b => (b as f64 / 1e9, "GB"),
    };
    let text = format!("{value:.1}");
    match locale {
        Locale::En => format!("{text} {unit}"),
        Locale::Pl => format!("{} {unit}", text.replace('.', ",")),
    }
}

/// A result's bit rate as the peer reported it.
pub fn bitrate(locale: Locale, kbps: u64) -> String {
    match locale {
        Locale::En => format!("{kbps} kbps"),
        Locale::Pl => format!("{kbps} kb/s"),
    }
}

/// The player's tooltip for a transcoded stream: `target` and `source` are quality labels.
pub fn quality_transcoded_hint(locale: Locale, target: &str, source: &str) -> String {
    match locale {
        Locale::En => format!("Transcoded to {target} from the source file {source}"),
        Locale::Pl => format!("Transkodowane do {target} z pliku źródłowego {source}"),
    }
}

/// How many results the search has and how many are listed.
pub fn soulseek_results(locale: Locale, total: usize, shown: usize) -> String {
    let n = total as u64;
    match locale {
        Locale::En if shown < total => format!("Showing {shown} of {total} files"),
        Locale::En => format!("{total} {}", if total == 1 { "file" } else { "files" }),
        Locale::Pl if shown < total => format!("Pokazano {shown} z {total} plików"),
        Locale::Pl => pl_count(n, "plik", "pliki", "plików"),
    }
}

// ---- remote machine learning (M12, D-395) -------------------------------------------------------------------------

/// A server's error as the hub words it, in the interface language when it is a known one.
fn remote_ml_reason(locale: Locale, error: &str) -> String {
    match (locale, error) {
        (Locale::Pl, "cannot connect") => "nie można się połączyć".into(),
        (Locale::Pl, "no answer in time") => "brak odpowiedzi na czas".into(),
        (Locale::Pl, "the API key is missing or wrong") => "brak klucza API albo zły klucz".into(),
        (Locale::Pl, e) if e.starts_with("it runs a different model") => {
            format!(
                "działa na innym modelu{}",
                &e["it runs a different model".len()..]
            )
        }
        (_, e) => e.to_owned(),
    }
}

/// `5 to move · 1 name taken · 3 in place`.
pub fn org_summary(locale: Locale, planned: i64, collisions: i64, unchanged: i64) -> String {
    match locale {
        Locale::En => format!(
            "{planned} to move · {collisions} {} taken · {unchanged} in place",
            if collisions == 1 { "name" } else { "names" }
        ),
        Locale::Pl => format!(
            "Do przeniesienia: {planned} · zajęte nazwy: {collisions} · na miejscu: {unchanged}"
        ),
    }
}

/// `3 files already in place`.
pub fn org_unchanged(locale: Locale, files: usize) -> String {
    match locale {
        Locale::En => format!(
            "{files} {} already in place",
            if files == 1 { "file" } else { "files" }
        ),
        Locale::Pl => format!("Plików już na miejscu: {files}"),
    }
}

/// The apply button: `Apply` / `Move 5 files? Click again` (a copy says copy).
pub fn org_apply(locale: Locale, copy: bool, files: i64, armed: bool) -> String {
    match (locale, armed, copy) {
        (Locale::En, false, _) => "Apply".into(),
        (Locale::Pl, false, _) => "Zastosuj".into(),
        (Locale::En, true, false) => format!("Move {files} files? Click again"),
        (Locale::En, true, true) => format!("Copy {files} files? Click again"),
        (Locale::Pl, true, false) => format!("Przenieść pliki ({files})? Kliknij ponownie"),
        (Locale::Pl, true, true) => format!("Skopiować pliki ({files})? Kliknij ponownie"),
    }
}

/// The undo button: `Undo` / `Undo this run? Click again`.
pub fn org_undo(locale: Locale, armed: bool) -> String {
    match (locale, armed) {
        (Locale::En, false) => "Undo".into(),
        (Locale::Pl, false) => "Cofnij".into(),
        (Locale::En, true) => "Undo this run? Click again".into(),
        (Locale::Pl, true) => "Cofnąć ten przebieg? Kliknij ponownie".into(),
    }
}

/// The identification apply button: `Apply` / `Write tags into 12 files? Click again`.
pub fn ident_apply(locale: Locale, files: usize, armed: bool) -> String {
    match (locale, armed) {
        (Locale::En, false) => "Apply".into(),
        (Locale::Pl, false) => "Zastosuj".into(),
        (Locale::En, true) => format!(
            "Write tags into {files} {}? Click again",
            if files == 1 { "file" } else { "files" }
        ),
        (Locale::Pl, true) => format!("Zapisać tagi w plikach ({files})? Kliknij ponownie"),
    }
}

/// The identification undo button: `Undo` / `Undo this apply? Click again`.
pub fn ident_undo(locale: Locale, armed: bool) -> String {
    match (locale, armed) {
        (Locale::En, false) => "Undo".into(),
        (Locale::Pl, false) => "Cofnij".into(),
        (Locale::En, true) => "Undo this apply? Click again".into(),
        (Locale::Pl, true) => "Cofnąć to zastosowanie? Kliknij ponownie".into(),
    }
}

/// A duplicate copy's delete button: `Delete` / `Delete the file from disk? Click again` (an album copy
/// counts its files).
pub fn dup_delete(locale: Locale, files: usize, armed: bool) -> String {
    match (locale, armed, files) {
        (Locale::En, false, _) => "Delete".into(),
        (Locale::Pl, false, _) => "Usuń".into(),
        (Locale::En, true, 1) => "Delete the file from disk? Click again".into(),
        (Locale::Pl, true, 1) => "Usunąć plik z dysku? Kliknij ponownie".into(),
        (Locale::En, true, n) => format!("Delete {n} files from disk? Click again"),
        (Locale::Pl, true, n) => format!("Usunąć pliki z dysku ({n})? Kliknij ponownie"),
    }
}

/// A group's button for every copy but the suggested one.
pub fn dup_delete_rest(locale: Locale, files: usize, armed: bool) -> String {
    match (locale, armed) {
        (Locale::En, false) => "Delete the others in the group".into(),
        (Locale::Pl, false) => "Usuń pozostałe w grupie".into(),
        (Locale::En, true) => format!("Delete {files} other files from disk? Click again"),
        (Locale::Pl, true) => format!("Usunąć pozostałe pliki z dysku ({files})? Kliknij ponownie"),
    }
}

/// How often a copy was played: `3 plays` / `Odtworzenia: 3`.
pub fn dup_plays(locale: Locale, plays: i64) -> String {
    match locale {
        Locale::En => format!("{plays} {}", if plays == 1 { "play" } else { "plays" }),
        Locale::Pl => format!("Odtworzenia: {plays}"),
    }
}

/// An album copy's size: `12 songs` / `Utwory: 12`.
pub fn dup_songs(locale: Locale, songs: i64) -> String {
    match locale {
        Locale::En => format!("{songs} {}", if songs == 1 { "song" } else { "songs" }),
        Locale::Pl => format!("Utwory: {songs}"),
    }
}

/// How many groups there are: `4 groups` / `Grupy: 4`.
pub fn dup_groups(locale: Locale, groups: i64) -> String {
    match locale {
        Locale::En => format!("{groups} {}", if groups == 1 { "group" } else { "groups" }),
        Locale::Pl => format!("Grupy: {groups}"),
    }
}

/// The library totals above the health cards.
pub fn health_totals(locale: Locale, albums: i64, tracks: i64, with_lyrics: i64) -> String {
    match locale {
        Locale::En => format!("{albums} albums · {tracks} songs · {with_lyrics} with lyrics"),
        Locale::Pl => format!("Albumy: {albums} · utwory: {tracks} · z tekstem: {with_lyrics}"),
    }
}

/// An album's share of songs with stored lyrics.
pub fn health_lyrics_share(locale: Locale, with: i64, all: i64) -> String {
    match locale {
        Locale::En => format!("Lyrics for {with} of {all} songs"),
        Locale::Pl => format!("Teksty: {with} z {all} utworów"),
    }
}

/// A running fix: `Fetching… 2/5`.
pub fn health_working(locale: Locale, done: usize, all: usize) -> String {
    match locale {
        Locale::En => format!("Fetching… {done}/{all}"),
        Locale::Pl => format!("Pobieram… {done}/{all}"),
    }
}

/// The button under a partial list.
pub fn health_more(locale: Locale, left: i64) -> String {
    match locale {
        Locale::En => format!("Show more ({left} left)"),
        Locale::Pl => format!("Pokaż więcej (zostało: {left})"),
    }
}

/// The batch search button: every album without a release match.
pub fn ident_search_all(locale: Locale, armed: bool) -> String {
    match (locale, armed) {
        (Locale::En, false) => "Search for every unmatched album".into(),
        (Locale::Pl, false) => "Szukaj dla wszystkich bez dopasowania".into(),
        (Locale::En, true) => "Search for every unmatched album? Click again".into(),
        (Locale::Pl, true) => "Szukać dla wszystkich bez dopasowania? Kliknij ponownie".into(),
    }
}

/// `Albums queued for search: 5`.
pub fn ident_queued(locale: Locale, albums: i64) -> String {
    match locale {
        Locale::En => format!("Albums queued for search: {albums}"),
        Locale::Pl => format!("Albumy w kolejce do wyszukania: {albums}"),
    }
}

/// `Working on CUDA · 12 tracks`.
pub fn remote_ml_ok(locale: Locale, provider: &str, tracks: u64) -> String {
    let on = provider.to_uppercase();
    match locale {
        Locale::En => format!(
            "Working on {on} · {tracks} {} analysed",
            if tracks == 1 { "track" } else { "tracks" }
        ),
        Locale::Pl => format!("Działa na {on} · przeanalizowane utwory: {tracks}"),
    }
}

/// `Not working: cannot connect. Analysis runs on this server.`
pub fn remote_ml_error(locale: Locale, error: &str) -> String {
    let why = remote_ml_reason(locale, error);
    match locale {
        Locale::En => format!("Not working: {why}. Analysis runs on this server meanwhile."),
        Locale::Pl => format!("Nie działa: {why}. Do tego czasu analiza działa na tym serwerze."),
    }
}

// ---- notifications (M8, D-393) ----------------------------------------------------------------------------------

/// The bell's accessible name, with the unread count.
pub fn notifications_label(locale: Locale, unread: i64) -> String {
    let n = whole(unread);
    match (locale, n) {
        (Locale::En, 0) => "Notifications".into(),
        (Locale::En, n) => format!("Notifications ({n} unread)"),
        (Locale::Pl, 0) => "Powiadomienia".into(),
        (Locale::Pl, n) => format!("Powiadomienia (nieprzeczytane: {n})"),
    }
}

/// The panel's header: `3 alerts · 1 new`.
pub fn alerts_count(locale: Locale, total: usize, unread: usize) -> String {
    let t = total as u64;
    let head = match (locale, pl_plural(t)) {
        (Locale::En, _) => format!("{t} {}", if t == 1 { "alert" } else { "alerts" }),
        (Locale::Pl, PlPlural::One) => format!("{t} powiadomienie"),
        (Locale::Pl, PlPlural::Few) => format!("{t} powiadomienia"),
        (Locale::Pl, PlPlural::Many) => format!("{t} powiadomień"),
    };
    match (locale, unread) {
        (_, 0) => head,
        (Locale::En, u) => format!("{head} · {u} new"),
        (Locale::Pl, u) => format!("{head} · nowe: {u}"),
    }
}

fn files(locale: Locale, n: i64) -> String {
    let n = whole(n);
    match (locale, pl_plural(n)) {
        (Locale::En, _) => format!("{n} {}", if n == 1 { "file" } else { "files" }),
        (Locale::Pl, PlPlural::One) => format!("{n} plik"),
        (Locale::Pl, PlPlural::Few) => format!("{n} pliki"),
        (Locale::Pl, PlPlural::Many) => format!("{n} plików"),
    }
}

fn failure_reason(locale: Locale, reason: &str) -> String {
    match (locale, reason) {
        (Locale::Pl, "remote_rejected") => "źródło odmówiło".into(),
        (Locale::Pl, "remote_failed") => "błąd po stronie źródła".into(),
        (Locale::Pl, "timed_out") => "przekroczono czas".into(),
        (Locale::Pl, "source_missing") => "brak pliku u źródła".into(),
        (Locale::Pl, "destination_exists") => "plik już istnieje".into(),
        (Locale::Pl, "ingest_failed") => "nie udało się dodać do biblioteki".into(),
        (Locale::Pl, "settings_changed") => "zmieniono ustawienia".into(),
        (Locale::Pl, "manual") => "przerwano ręcznie".into(),
        (Locale::Pl, _) => "błąd".into(),
        (Locale::En, r) => r.replace('_', " "),
    }
}

/// A Soulseek download alert's line: `Post by Bjork: 3 files added to your library`.
pub fn download_alert(
    locale: Locale,
    done: bool,
    album: &str,
    artist: &str,
    n: i64,
    reason: Option<&str>,
) -> String {
    let count = files(locale, n);
    let few = matches!(pl_plural(whole(n)), PlPlural::Few);
    match (locale, done) {
        (Locale::En, true) => format!("{album} by {artist}: {count} added to your library"),
        (Locale::En, false) => format!(
            "{album} by {artist}: {count} could not be downloaded ({})",
            failure_reason(locale, reason.unwrap_or("failed"))
        ),
        (Locale::Pl, true) => format!(
            "{album} – {artist}: {count} {} do biblioteki",
            if n == 1 {
                "dodany"
            } else if few {
                "dodane"
            } else {
                "dodanych"
            }
        ),
        (Locale::Pl, false) => format!(
            "{album} – {artist}: nie udało się pobrać ({count}; {})",
            failure_reason(locale, reason.unwrap_or("failed"))
        ),
    }
}

/// The enrichment failures alert's line, from its counts.
pub fn enrichment_failures(locale: Locale, total: i64, parts: &[(&str, i64)]) -> String {
    let named: Vec<String> = parts
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(k, n)| {
            let (one, many) = match (locale, *k) {
                (Locale::En, "artist") => ("artist", "artists"),
                (Locale::En, "track") => ("track", "tracks"),
                (Locale::En, "audio") => ("audio analysis", "audio analyses"),
                (Locale::En, "vibe") => ("vibe embedding", "vibe embeddings"),
                (Locale::En, "scan") => ("fingerprint", "fingerprints"),
                (Locale::En, _) => ("podcast", "podcasts"),
                (Locale::Pl, "artist") => ("wykonawcy", "wykonawcy"),
                (Locale::Pl, "track") => ("utwory", "utwory"),
                (Locale::Pl, "audio") => ("analizy dźwięku", "analizy dźwięku"),
                (Locale::Pl, "vibe") => ("wektory brzmienia", "wektory brzmienia"),
                (Locale::Pl, "scan") => ("odciski", "odciski"),
                (Locale::Pl, _) => ("podcasty", "podcasty"),
            };
            match locale {
                // English counts first, as the server writes it: `2 tracks`.
                Locale::En => format!("{n} {}", if *n == 1 { one } else { many }),
                // Polish names the kind first, so one plural form fits every count: `utwory 2`.
                Locale::Pl => format!("{many} {n}"),
            }
        })
        .collect();
    let t = whole(total);
    match locale {
        Locale::En => format!(
            "{t} {} could not be enriched: {}.",
            if t == 1 { "item" } else { "items" },
            named.join(", ")
        ),
        Locale::Pl => format!(
            "Nie udało się wzbogacić {t} {}: {}.",
            "pozycji",
            named.join(", ")
        ),
    }
}

/// `The slskd API key cannot be read`.
pub fn unreadable_secret(locale: Locale, key: &str) -> String {
    match (locale, key) {
        (Locale::En, "acoustidApiKey") => "The AcoustID API key cannot be read".into(),
        (Locale::En, "fanartApiKey") => "The fanart.tv API key cannot be read".into(),
        (Locale::En, "slskdApiKey") => "The slskd API key cannot be read".into(),
        (Locale::En, "machineLearningApiKey") => {
            "The machine learning API key cannot be read".into()
        }
        (Locale::En, _) => "A stored secret cannot be read".into(),
        (Locale::Pl, "acoustidApiKey") => "Nie można odczytać klucza API AcoustID".into(),
        (Locale::Pl, "fanartApiKey") => "Nie można odczytać klucza API fanart.tv".into(),
        (Locale::Pl, "slskdApiKey") => "Nie można odczytać klucza API slskd".into(),
        (Locale::Pl, "machineLearningApiKey") => {
            "Nie można odczytać klucza API uczenia maszynowego".into()
        }
        (Locale::Pl, _) => "Nie można odczytać zapisanego sekretu".into(),
    }
}

/// How long ago, from seconds: `just now`, `5 min ago`, `3 h ago`, `2 days ago`.
pub fn time_ago(locale: Locale, secs: i64) -> String {
    let secs = secs.max(0);
    let (m, h, d) = (secs / 60, secs / 3600, secs / 86_400);
    match locale {
        Locale::En if m < 1 => "just now".into(),
        Locale::En if h < 1 => format!("{m} min ago"),
        Locale::En if d < 1 => format!("{h} h ago"),
        Locale::En => format!("{d} {} ago", if d == 1 { "day" } else { "days" }),
        Locale::Pl if m < 1 => "przed chwilą".into(),
        Locale::Pl if h < 1 => format!("{m} min temu"),
        Locale::Pl if d < 1 => format!("{h} godz. temu"),
        Locale::Pl => format!("{d} {} temu", if d == 1 { "dzień" } else { "dni" }),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_grab_reads_queued_then_its_download_progress() {
        use super::{Locale::Pl, grab_progress};
        assert_eq!(grab_progress(Pl, 7, 0, 0, 0), "W kolejce: 7 plików");
        assert_eq!(grab_progress(Pl, 7, 3, 0, 4), "Pobieranie: 3/7");
        assert_eq!(grab_progress(Pl, 7, 7, 0, 0), "Pobrano: 7/7");
        assert_eq!(grab_progress(Pl, 7, 6, 1, 0), "Pobrano: 6/7, nieudane: 1");
        assert_eq!(
            grab_progress(super::Locale::En, 7, 3, 0, 4),
            "Downloading: 3/7"
        );
    }

    use super::*;

    #[test]
    fn an_album_add_says_what_was_added_skipped_and_refused() {
        let en = |a, e, i| album_added_to_playlist(Locale::En, "Road", a, e, i);
        let pl = |a, e, i| album_added_to_playlist(Locale::Pl, "Road", a, e, i);
        assert_eq!(en(12, 0, 0), "Added 12 songs to Road");
        assert_eq!(en(1, 0, 0), "Added 1 song to Road");
        assert_eq!(
            en(10, 2, 0),
            "Added 10 songs to Road; 2 already there were skipped"
        );
        assert_eq!(
            en(10, 1, 0),
            "Added 10 songs to Road; 1 already there was skipped"
        );
        assert_eq!(en(0, 12, 0), "All 12 songs are already in Road");
        assert_eq!(en(0, 1, 0), "Already in Road");
        assert_eq!(
            en(3, 0, 1),
            "Added 3 songs to Road; 1 song couldn't be added"
        );
        assert_eq!(
            en(0, 2, 3),
            "Nothing new added to Road; 2 already there were skipped; 3 songs couldn't be added"
        );
        assert_eq!(
            en(0, 0, 2),
            "Nothing new added to Road; 2 songs couldn't be added"
        );

        assert_eq!(pl(12, 0, 0), "Dodano 12 utworów do playlisty „Road”");
        assert_eq!(pl(1, 0, 0), "Dodano 1 utwór do playlisty „Road”");
        assert_eq!(pl(3, 0, 0), "Dodano 3 utwory do playlisty „Road”");
        assert_eq!(
            pl(10, 2, 0),
            "Dodano 10 utworów do playlisty „Road”; pominięto już obecne: 2"
        );
        assert_eq!(
            pl(0, 12, 0),
            "Wszystkie utwory (12) są już na playliście „Road”"
        );
        assert_eq!(pl(0, 1, 0), "Ten utwór jest już na playliście „Road”");
        assert_eq!(
            pl(0, 2, 3),
            "Nic nowego nie dodano do playlisty „Road”; pominięto już obecne: 2; nie udało się dodać: 3"
        );
    }

    #[test]
    fn locale_ids_round_trip_and_unknown_is_rejected() {
        for l in Locale::ALL {
            assert_eq!(Locale::parse(l.id()), Some(l));
        }
        assert_eq!(Locale::parse("de"), None);
        assert_eq!(Locale::parse("PL"), None);
        assert_eq!(Locale::parse(""), None);
    }

    #[test]
    fn browser_tags_match_by_primary_subtag() {
        assert_eq!(Locale::from_tag("pl-PL"), Some(Locale::Pl));
        assert_eq!(Locale::from_tag("PL"), Some(Locale::Pl));
        assert_eq!(Locale::from_tag("en_GB"), Some(Locale::En));
        assert_eq!(Locale::from_tag("de-DE"), None);
        assert_eq!(Locale::from_tag(""), None);
    }

    #[test]
    fn every_message_is_translated_and_has_no_raw_key() {
        for &m in Msg::ALL {
            for l in Locale::ALL {
                let t = m.text(l);
                assert!(!t.trim().is_empty(), "{m:?} empty in {l:?}");
                // A compound key (`SettingsTitle`) must never leak; one-word keys may equal their English text.
                let key = format!("{m:?}");
                if key.chars().filter(char::is_ascii_uppercase).count() > 1 {
                    assert!(!t.contains(&key), "{m:?} shows its key in {l:?}");
                }
                assert!(!t.contains('<'), "{m:?} must stay plain text");
            }
        }
        assert_eq!(Msg::SettingsTitle.text(Locale::Pl), "Ustawienia");
    }

    #[test]
    fn polish_plural_categories() {
        use PlPlural::*;
        for (n, want) in [
            (0, Many),
            (1, One),
            (2, Few),
            (4, Few),
            (5, Many),
            (12, Many),
            (14, Many),
            (21, Many),
            (22, Few),
            (25, Many),
            (101, Many),
            (112, Many),
            (122, Few),
        ] {
            assert_eq!(pl_plural(n), want, "n = {n}");
        }
    }

    #[test]
    fn track_count_sentences() {
        assert_eq!(track_count(Locale::Pl, 1), "1 utwór");
        assert_eq!(track_count(Locale::Pl, 2), "2 utwory");
        assert_eq!(track_count(Locale::Pl, 5), "5 utworów");
        assert_eq!(track_count(Locale::Pl, 12), "12 utworów");
        assert_eq!(track_count(Locale::Pl, 22), "22 utwory");
        assert_eq!(track_count(Locale::Pl, 25), "25 utworów");
        assert_eq!(track_count(Locale::Pl, 0), "0 utworów");
        assert_eq!(track_count(Locale::En, 1), "1 track");
        assert_eq!(track_count(Locale::En, 0), "0 tracks");
        assert_eq!(track_count(Locale::En, 2), "2 tracks");
        assert_eq!(track_count(Locale::Pl, -3), "0 utworów");
    }

    #[test]
    fn library_counts_use_the_three_polish_forms() {
        let pl = |f: fn(Locale, i64) -> String| [1, 2, 5, 12, 22].map(|n| f(Locale::Pl, n));
        assert_eq!(
            pl(album_count),
            [
                "1 album",
                "2 albumy",
                "5 albumów",
                "12 albumów",
                "22 albumy"
            ]
        );
        assert_eq!(
            pl(playlist_count),
            [
                "1 playlista",
                "2 playlisty",
                "5 playlist",
                "12 playlist",
                "22 playlisty"
            ]
        );
        assert_eq!(
            pl(artist_count),
            [
                "1 artysta",
                "2 artystów",
                "5 artystów",
                "12 artystów",
                "22 artystów"
            ]
        );
        assert_eq!(
            pl(song_count),
            [
                "1 utwór",
                "2 utwory",
                "5 utworów",
                "12 utworów",
                "22 utwory"
            ]
        );
        assert_eq!(artist_count(Locale::En, 1), "1 artist");
        assert_eq!(album_count(Locale::En, 0), "0 albums");
        assert_eq!(playlist_count(Locale::En, 3), "3 playlists");
        assert_eq!(song_count(Locale::En, 1), "1 song");
    }

    #[test]
    fn pagination_and_duration_sentences() {
        assert_eq!(page_of(Locale::En, 2, 3), "Page 2 of 3");
        assert_eq!(page_of(Locale::Pl, 2, 3), "Strona 2 z 3");
        assert_eq!(page_range(Locale::En, 0, 40, 120), "1–40 of 120");
        assert_eq!(page_range(Locale::En, 80, 40, 120), "81–120 of 120");
        assert_eq!(page_range(Locale::En, 0, 0, 0), "0 of 0");
        assert_eq!(page_range(Locale::Pl, 40, 40, 120), "41–80 z 120");
        assert_eq!(page_range(Locale::Pl, 0, 0, 0), "0 z 0");
        assert_eq!(total_duration(Locale::En, 0), "0 min");
        assert_eq!(total_duration(Locale::En, 59), "0 min");
        assert_eq!(total_duration(Locale::En, 245), "4 min");
        assert_eq!(total_duration(Locale::En, 3900), "1 hr 5 min");
        assert_eq!(total_duration(Locale::Pl, 3900), "1 godz. 5 min");
        assert_eq!(total_duration(Locale::Pl, 245), "4 min");
    }

    #[test]
    fn playlist_sentences_keep_names_verbatim() {
        let name = "Zażółć \"<b>\"";
        for l in Locale::ALL {
            for text in [
                play_named(l, name),
                delete_playlist_confirm(l, name),
                added_to_playlist(l, name, true),
                added_to_playlist(l, name, false),
            ] {
                assert!(text.contains(name), "{text}");
                assert!(text.len() > name.len() + 3, "{text}");
            }
        }
        assert_eq!(
            delete_playlist_confirm(Locale::En, "Road"),
            "Are you sure you want to delete \"Road\"? This action cannot be undone."
        );
        assert_eq!(
            delete_playlist_confirm(Locale::Pl, "Road"),
            "Czy na pewno chcesz usunąć „Road”? Tej operacji nie można cofnąć."
        );
        assert_eq!(added_to_playlist(Locale::En, "Road", true), "Added to Road");
        assert_eq!(
            added_to_playlist(Locale::En, "Road", false),
            "Already in Road"
        );
        assert_eq!(
            added_to_playlist(Locale::Pl, "Road", true),
            "Dodano do playlisty „Road”"
        );
        assert_eq!(play_named(Locale::Pl, "Abbey Road"), "Odtwórz: Abbey Road");
        assert_eq!(play_named(Locale::En, "Abbey Road"), "Play Abbey Road");
    }

    #[test]
    fn soulseek_sentences() {
        assert_eq!(file_size(Locale::En, 999), "999 B");
        assert_eq!(file_size(Locale::En, 30_000_000), "30.0 MB");
        assert_eq!(file_size(Locale::Pl, 1_234_567), "1,2 MB");
        assert_eq!(file_size(Locale::Pl, 1 << 30), "1,1 GB");
        assert_eq!(bitrate(Locale::Pl, 320), "320 kb/s");
        assert_eq!(soulseek_results(Locale::En, 1, 1), "1 file");
        assert_eq!(
            soulseek_results(Locale::En, 250, 100),
            "Showing 100 of 250 files"
        );
        assert_eq!(soulseek_results(Locale::Pl, 3, 3), "3 pliki");
        assert_eq!(soulseek_results(Locale::Pl, 12, 12), "12 plików");
        assert_eq!(
            soulseek_results(Locale::Pl, 250, 100),
            "Pokazano 100 z 250 plików"
        );
    }

    #[test]
    fn polish_is_translated_except_words_shared_by_both_languages() {
        // Polish must actually be translated: only names that are the same word in both languages may match.
        let same: Vec<Msg> = Msg::ALL
            .iter()
            .copied()
            .filter(|m| m.text(Locale::En) == m.text(Locale::Pl))
            .collect();
        assert_eq!(
            same,
            vec![
                Msg::NavRadio,
                Msg::RoleAdministrator,
                Msg::AvatarPanda,
                Msg::AvatarRobot,
                Msg::NavSoulseek,
                Msg::EqRock,
                Msg::EqPop,
                Msg::EqJazz,
                Msg::EqLoudness,
                Msg::ColumnAlbum,
                Msg::AlbumEyebrow,
                Msg::PodcastAlbum, // the lock screen's album line for an episode
                Msg::PodcastEyebrow,
                Msg::AiBadge,
            ]
        );
        assert!(Msg::ALL.len() >= 364, "{}", Msg::ALL.len());
    }

    #[test]
    fn settings_sentences_keep_names_and_dates_verbatim() {
        let name = "Zażółć <b>";
        for l in Locale::ALL {
            assert!(type_name_to_confirm(l, name).contains(name));
            let dates = token_dates(l, "2026-11-23T10:00:00Z", Some("2026-11-24"));
            assert!(dates.contains("2026-11-23T10:00:00Z") && dates.contains("2026-11-24"));
        }
        assert_eq!(
            type_name_to_confirm(Locale::Pl, "Ala"),
            "Aby potwierdzić, wpisz dokładnie: Ala"
        );
        assert_eq!(
            type_name_to_confirm(Locale::En, "Ala"),
            "Type Ala exactly to confirm"
        );
        assert_eq!(
            token_dates(Locale::Pl, "X", None),
            "Utworzono X · Ostatnie użycie: nigdy"
        );
        assert_eq!(
            token_dates(Locale::En, "X", None),
            "Created X · Last used never"
        );
        assert_eq!(profile_count(Locale::En, 2, 5), "2 / 5 profiles");
        assert_eq!(profile_count(Locale::Pl, 1, 5), "Profile: 1 / 5");
    }

    #[test]
    fn catalogue_sentences_start_with_a_capital() {
        // Text is shown as written (no lowercasing stylesheet), so a sentence or a heading must be written
        // capitalised. Exceptions: fragments used inside another sentence, the product name slskd, and
        // abbreviations.
        let inline = [
            Msg::TheMusicDirectory,
            Msg::UnknownError,
            Msg::SlskdAddressPlaceholder,
            Msg::EpisodePlayed, // the last part of an episode's `date · length · played` line
        ];
        for &m in Msg::ALL {
            if inline.contains(&m) {
                continue;
            }
            for l in Locale::ALL {
                let t = m.text(l);
                let first = t.chars().next().unwrap_or(' ');
                assert!(
                    !first.is_lowercase() || t.starts_with("slskd"),
                    "{m:?} starts with a small letter in {l:?}: {t}"
                );
            }
        }
    }

    #[test]
    fn messages_with_arguments_keep_the_argument_in_both_languages() {
        let arg = "Zażółć <b>";
        for l in Locale::ALL {
            for text in [
                listening_as(l, arg),
                sign_in_to(l, arg),
                owner_account_intro(l, arg),
                scanning_dir(l, arg),
                scan_failed(l, arg),
                added_to_queue(l, arg),
                sleep_timer_left(l, arg),
                queue_action(l, QueueAction::Play, arg),
                queue_action(l, QueueAction::Pause, arg),
                queue_action(l, QueueAction::MoveUp, arg),
                queue_action(l, QueueAction::MoveDown, arg),
                queue_action(l, QueueAction::Remove, arg),
            ] {
                assert!(text.contains(arg), "{text}");
                assert!(text.len() > arg.len() + 3, "{text}");
            }
        }
        assert_eq!(listening_as(Locale::Pl, "Ala"), "Słuchasz jako Ala");
        assert_eq!(added_to_queue(Locale::Pl, "X"), "Dodano „X” do kolejki");
        assert_eq!(added_to_queue(Locale::En, "X"), "Added “X” to the queue");
        assert_eq!(
            queue_action(Locale::En, QueueAction::Remove, "Song"),
            "Remove Song from the queue"
        );
    }

    #[test]
    fn the_queue_header_and_clear_dialog_count_tracks() {
        assert_eq!(queue_count(Locale::En, 1), "1 track in the queue");
        assert_eq!(queue_count(Locale::En, 3), "3 tracks in the queue");
        assert_eq!(queue_count(Locale::Pl, 3), "3 utwory w kolejce");
        assert_eq!(queue_count(Locale::Pl, 5), "5 utworów w kolejce");
        assert_eq!(
            clear_queue_message(Locale::En, 1),
            "This removes the only track from the queue."
        );
        assert_eq!(
            clear_queue_message(Locale::En, 4),
            "This removes all 4 tracks from the queue."
        );
        assert!(clear_queue_message(Locale::Pl, 4).contains('4'));
    }

    #[test]
    fn sleep_presets_read_naturally() {
        let en: Vec<String> = [15, 30, 45, 60, 90, 120]
            .map(|m| sleep_preset(Locale::En, m))
            .into();
        assert_eq!(
            en,
            [
                "15 minutes",
                "30 minutes",
                "45 minutes",
                "1 hour",
                "90 minutes",
                "2 hours"
            ]
        );
        let pl: Vec<String> = [15, 30, 45, 60, 90, 120]
            .map(|m| sleep_preset(Locale::Pl, m))
            .into();
        assert_eq!(
            pl,
            [
                "15 minut",
                "30 minut",
                "45 minut",
                "1 godzina",
                "90 minut",
                "2 godziny"
            ]
        );
        assert_eq!(sleep_preset(Locale::Pl, 2), "2 minuty");
        assert_eq!(sleep_preset(Locale::Pl, 1), "1 minuta");
        assert_eq!(sleep_preset(Locale::Pl, 300), "5 godzin");
    }

    #[test]
    fn sign_in_errors_localize_only_the_known_rejection() {
        let bad = UiError::sign_in(Some(401), "Invalid credentials".into());
        assert_eq!(
            bad.text(Locale::Pl),
            "Nieprawidłowa nazwa użytkownika lub hasło"
        );
        assert_eq!(bad.text(Locale::En), "Invalid credentials");
        let other = UiError::sign_in(Some(429), "Too many attempts, wait 60s".into());
        assert_eq!(other.text(Locale::Pl), "Too many attempts, wait 60s");
        let offline = UiError::sign_in(None, "network down".into());
        assert_eq!(offline.text(Locale::Pl), "network down");
    }

    #[test]
    fn grouped_counts_follow_each_locales_digit_grouping() {
        assert_eq!(grouped(Locale::En, 1234567), "1,234,567");
        assert_eq!(grouped(Locale::En, 999), "999");
        assert_eq!(grouped(Locale::Pl, 1234), "1234");
        assert_eq!(grouped(Locale::Pl, 12345), "12\u{a0}345");
        assert_eq!(track_total(Locale::En, 1), "1 track");
        assert_eq!(track_total(Locale::En, 1234567), "1,234,567 tracks");
        assert_eq!(track_total(Locale::Pl, 22), "22 utwory");
        assert_eq!(track_total(Locale::Pl, 12345), "12\u{a0}345 utworów");
        assert_eq!(song_total(Locale::En, 0), "0 songs");
        assert_eq!(song_total(Locale::Pl, 1), "1 utwór");
    }

    #[test]
    fn radio_sentences_have_whole_polish_forms() {
        let pl = |f: fn(Locale, i64) -> String| [1, 2, 5, 22].map(|n| f(Locale::Pl, n));
        assert_eq!(
            pl(station_count),
            ["1 stacja", "2 stacje", "5 stacji", "22 stacje"]
        );
        assert_eq!(
            pl(genre_count),
            ["1 gatunek", "2 gatunki", "5 gatunków", "22 gatunki"]
        );
        assert_eq!(
            pl(decade_count),
            ["1 dekada", "2 dekady", "5 dekad", "22 dekady"]
        );
        assert_eq!(station_count(Locale::En, 1), "1 station");
        assert_eq!(
            radio_description(Locale::En, 2),
            "2 stations, each an endless shuffle from your own music"
        );
        assert_eq!(
            radio_description(Locale::Pl, 5),
            "5 stacji – każda losuje bez końca z Twojej muzyki"
        );
        assert_eq!(decade_name(Locale::En, 1980), "80s");
        assert_eq!(decade_name(Locale::En, 1900), "00s");
        assert_eq!(decade_name(Locale::En, 2010), "2010s");
        assert_eq!(decade_name(Locale::Pl, 1980), "lata 80.");
        assert_eq!(decade_name(Locale::Pl, 1850), "lata 1850.");
        assert_eq!(
            station_too_few(Locale::Pl, "Rock", 5, 15),
            "Za mało utworów dla tej stacji radiowej\nRock: znaleziono 5, potrzeba 15"
        );
        assert_eq!(
            sound_rebuild_line(Locale::En, RebuildStep::Vectors, 1234, 5000),
            "Building sound vectors: 1,234 of 5,000 songs."
        );
        assert_eq!(
            sound_rebuild_line(Locale::Pl, RebuildStep::Moods, 0, 1),
            "Ocenianie nastrojów: 0 z 1 utworu."
        );
        assert_eq!(
            sound_rebuild_line(Locale::Pl, RebuildStep::Map, 1, 2),
            "Układanie mapy: 1 z 2 utworów."
        );
    }

    #[test]
    fn mix_and_vibe_sentences() {
        // Moved from `api::mixes::total_duration` (upstream `formatTotalDuration`), now per language.
        assert_eq!(mix_duration(Locale::En, 0), "1 min");
        assert_eq!(mix_duration(Locale::En, 29), "1 min");
        assert_eq!(mix_duration(Locale::En, 90), "2 min");
        assert_eq!(mix_duration(Locale::En, 59 * 60), "59 min");
        assert_eq!(mix_duration(Locale::Pl, 7200), "2 godz.");
        assert_eq!(mix_duration(Locale::En, 3600), "1 hr");
        assert_eq!(mix_duration(Locale::En, 3600 + 5 * 60 + 31), "1 hr 6 min");
        assert_eq!(
            mix_duration(Locale::Pl, 3600 + 5 * 60 + 31),
            "1 godz. 6 min"
        );
        assert_eq!(play_mix(Locale::En, "Mix", true), "shuffle play Mix");
        assert_eq!(
            vibe_name_matches(Locale::En, 0, "zz"),
            "no tracks named \"zz\" on the map"
        );
        assert_eq!(vibe_name_matches(Locale::En, 1, "zz"), "1 match on the map");
        assert_eq!(
            vibe_name_matches(Locale::En, 3, "zz"),
            "3 matches on the map"
        );
        assert_eq!(
            vibe_name_matches(Locale::Pl, 0, "zz"),
            "brak utworów o nazwie „zz” na mapie"
        );
        assert_eq!(
            vibe_name_matches(Locale::Pl, 3, "zz"),
            "3 trafienia na mapie"
        );
        assert_eq!(vibe_name_matches(Locale::Pl, 5, "zz"), "5 trafień na mapie");
        assert_eq!(similar_tracks(Locale::Pl, 1), "1 podobny utwór");
        assert_eq!(similar_tracks(Locale::Pl, 12), "12 podobnych utworów");
        assert_eq!(similar_tracks(Locale::En, 2), "2 similar tracks");
        assert_eq!(
            vibe_queued(Locale::Pl, 3),
            "Odtwarzanie w tym klimacie: w kolejce 3 pasujące utwory"
        );
        assert_eq!(
            vibe_queued(Locale::En, 20),
            "Playing this vibe: 20 matching tracks queued"
        );
        let arg = "Zażółć <b>";
        for l in Locale::ALL {
            for text in [
                station_no_tracks(l, arg),
                station_too_few(l, arg, 1, 2),
                mood_stations_note(l, arg),
                mix_save_failed(l, arg),
                play_mix(l, arg, false),
                play_mix(l, arg, true),
                add_named_to_queue(l, arg),
                vibe_name_matches(l, 0, arg),
                sound_search_failed(l, arg),
            ] {
                assert!(text.contains(arg), "{text}");
                assert!(text.len() > arg.len() + 3, "{text}");
            }
        }
    }
    #[test]
    fn podcast_sentences_decline_counts_and_keep_names() {
        use Locale::{En, Pl};
        assert_eq!(found_new_episodes(En, 0), "No new episodes found");
        assert_eq!(found_new_episodes(En, 1), "Found 1 new episode");
        assert_eq!(found_new_episodes(En, 7), "Found 7 new episodes");
        assert_eq!(found_new_episodes(Pl, 0), "Nie znaleziono nowych odcinków");
        assert_eq!(found_new_episodes(Pl, 1), "Znaleziono 1 nowy odcinek");
        assert_eq!(found_new_episodes(Pl, 3), "Znaleziono 3 nowe odcinki");
        assert_eq!(found_new_episodes(Pl, 12), "Znaleziono 12 nowych odcinków");
        assert_eq!(found_new_episodes(Pl, 22), "Znaleziono 22 nowe odcinki");

        assert_eq!(queued_podcasts(En, 1), "Queued 1 podcast for refresh");
        assert_eq!(queued_podcasts(En, 4), "Queued 4 podcasts for refresh");
        assert_eq!(
            queued_podcasts(Pl, 1),
            "Do odświeżenia w kolejce: 1 podcast"
        );
        assert_eq!(
            queued_podcasts(Pl, 4),
            "Do odświeżenia w kolejce: 4 podcasty"
        );
        assert_eq!(
            queued_podcasts(Pl, 13),
            "Do odświeżenia w kolejce: 13 podcastów"
        );

        assert_eq!(ai_hidden_items(En, 1), "1 AI-labelled item hidden");
        assert_eq!(ai_hidden_items(En, 3), "3 AI-labelled items hidden");
        assert_eq!(ai_hidden_items(Pl, 1), "Ukryto 1 pozycję oznaczoną jako AI");
        assert_eq!(ai_hidden_items(Pl, 3), "Ukryto 3 pozycje oznaczone jako AI");
        assert_eq!(
            ai_hidden_items(Pl, 5),
            "Ukryto 5 pozycji oznaczonych jako AI"
        );
        assert_eq!(
            ai_hidden_items(Pl, 14),
            "Ukryto 14 pozycji oznaczonych jako AI"
        );

        assert_eq!(percent_played(En, 43), "43% played");
        assert_eq!(percent_played(Pl, 43), "odsłuchano 43%");
        assert_eq!(
            because_you_listen(En, "News, Comedy"),
            "Because you listen to News, Comedy"
        );
        assert_eq!(
            because_you_listen(Pl, "News, Comedy"),
            "Bo słuchasz: News, Comedy"
        );
        assert_eq!(
            refresh_podcasts_failed(Pl, "Bad gateway"),
            "Nie udało się odświeżyć podcastów: Bad gateway"
        );
        assert_eq!(
            refresh_podcasts_failed(En, "Bad gateway"),
            "Couldn't refresh your podcasts: Bad gateway"
        );
    }

    #[test]
    fn disc_headers_name_the_disc_and_its_subtitle() {
        assert_eq!(disc_label(Locale::En, 2, None), "Disc 2");
        assert_eq!(disc_label(Locale::En, 1, Some("Live")), "Disc 1 — Live");
        assert_eq!(disc_label(Locale::Pl, 2, None), "Płyta 2");
        assert_eq!(disc_label(Locale::Pl, 3, Some("Demo")), "Płyta 3 — Demo");
    }

    #[test]
    fn album_facts_show_only_what_is_known() {
        assert_eq!(
            album_facts(Locale::En, Some(2004), 6, 120),
            "2004 • 6 songs, 2 min"
        );
        assert_eq!(
            album_facts(Locale::En, None, 1, 3600 + 300),
            "1 song, 1 hr 5 min"
        );
        assert_eq!(
            album_facts(Locale::Pl, Some(1999), 5, 0),
            "1999 • 5 utworów"
        );
        assert_eq!(
            album_facts(Locale::Pl, Some(1999), 2, 61),
            "1999 • 2 utwory, 1 min"
        );
        assert_eq!(album_facts(Locale::En, Some(2004), 0, 120), "2004");
        assert_eq!(album_facts(Locale::En, None, 0, 0), "");
    }

    #[test]
    fn changelog_sentences() {
        assert_eq!(whats_new_in(Locale::En, "0.3.0"), "What's new in v0.3.0");
        assert_eq!(whats_new_in(Locale::Pl, "0.3.0"), "Co nowego w v0.3.0");
        assert_eq!(
            changelog_open_heading(Locale::En, 1),
            "One thing is still open"
        );
        assert_eq!(
            changelog_open_heading(Locale::En, 3),
            "3 things are still open"
        );
        assert_eq!(
            changelog_open_heading(Locale::Pl, 1),
            "Jedna rzecz jest wciąż otwarta"
        );
        assert_eq!(
            changelog_open_heading(Locale::Pl, 3),
            "3 rzeczy są wciąż otwarte"
        );
        assert_eq!(
            changelog_open_heading(Locale::Pl, 5),
            "5 rzeczy jest wciąż otwartych"
        );
        assert_eq!(
            changelog_open_heading(Locale::Pl, 12),
            "12 rzeczy jest wciąż otwartych"
        );
        assert_eq!(
            changelog_open_heading(Locale::Pl, 22),
            "22 rzeczy są wciąż otwarte"
        );
        assert_eq!(changelog_from(Locale::En, "1.11"), "· from 1.11");
        assert_eq!(changelog_from(Locale::Pl, "1.11"), "· z wersji 1.11");
        let name = "Zażółć <b>";
        for l in Locale::ALL {
            assert!(changelog_note_from(l, name).contains(name));
        }
        assert_eq!(changelog_note_from(Locale::En, "Ala"), "A note from Ala");
        assert_eq!(changelog_note_from(Locale::Pl, "Ala"), "Notatka od: Ala");
        assert_eq!(changelog_said(Locale::En, true, true), "You said on");
        assert_eq!(changelog_said(Locale::En, false, true), "You said off");
        assert_eq!(changelog_said(Locale::En, false, false), "Off, unanswered");
        assert_eq!(
            changelog_said(Locale::Pl, true, true),
            "Twój wybór: włączone"
        );
        assert_eq!(
            changelog_said(Locale::Pl, false, false),
            "Wyłączone, bez odpowiedzi"
        );
    }

    #[test]
    fn release_dates_read_as_long_dates_in_each_language() {
        assert_eq!(
            changelog_date_line(Locale::En, "2026-11-01", false),
            "November 1, 2026"
        );
        assert_eq!(
            changelog_date_line(Locale::Pl, "2026-11-01", false),
            "1 listopada 2026"
        );
        assert_eq!(
            changelog_date_line(Locale::En, "2026-01-31", false),
            "January 31, 2026"
        );
        assert_eq!(
            changelog_date_line(Locale::Pl, "2026-05-03", false),
            "3 maja 2026"
        );
        assert_eq!(
            changelog_date_line(Locale::En, "2026-11-01", true),
            "November 1, 2026 · you haven't read it yet"
        );
        assert_eq!(
            changelog_date_line(Locale::Pl, "2026-11-01", true),
            "1 listopada 2026 · jeszcze nieprzeczytane"
        );
        // Anything that is not a real `YYYY-MM-DD` is shown as received.
        for odd in [
            "2026-13-01",
            "2026-02-30",
            "2026-11",
            "soon",
            "",
            "2026-11-01T00:00:00Z",
            "+2026-11-01",
        ] {
            assert_eq!(changelog_date_line(Locale::En, odd, false), odd, "{odd:?}");
        }
        assert_eq!(
            changelog_date_line(Locale::En, "2024-02-29", false),
            "February 29, 2024"
        );
        assert_eq!(
            changelog_date_line(Locale::En, "2025-02-29", false),
            "2025-02-29"
        );
    }

    #[test]
    fn discography_cards_show_year_and_track_count() {
        assert_eq!(
            album_card_line(Locale::En, Some(2004), 6),
            "2004 • 6 tracks"
        );
        assert_eq!(album_card_line(Locale::En, None, 1), "1 track");
        assert_eq!(album_card_line(Locale::Pl, Some(2004), 0), "2004");
        assert_eq!(
            album_card_line(Locale::Pl, Some(2004), 22),
            "2004 • 22 utwory"
        );
        assert_eq!(album_card_line(Locale::En, None, 0), "");
    }

    #[test]
    fn similar_artist_line_names_owned_albums_and_the_match() {
        assert_eq!(
            similar_artist_line(Locale::En, 3, Some(0.874)),
            "3 albums in library · 87% match"
        );
        assert_eq!(
            similar_artist_line(Locale::En, 0, Some(0.95)),
            "Artist · 95% match"
        );
        assert_eq!(similar_artist_line(Locale::Pl, 0, None), "Wykonawca");
        assert_eq!(
            similar_artist_line(Locale::Pl, 1, Some(0.5)),
            "1 album w bibliotece · 50% zgodności"
        );
    }

    #[test]
    fn stats_phrases_read_naturally_in_both_languages() {
        assert_eq!(stats_hours_value(Locale::En, 4722), "1.3");
        assert_eq!(stats_hours_value(Locale::Pl, 4722), "1,3");
        assert_eq!(stats_hours_value(Locale::En, 0), "0");
        assert_eq!(stats_hours_value(Locale::En, 3600 * 1234), "1,234");
        assert_eq!(
            stats_headline(Locale::En, 4722, "30d"),
            "About 1.3 hours of music · last 30 days"
        );
        assert_eq!(
            stats_headline(Locale::Pl, 4722, "all"),
            "Około 1,3 godz. muzyki"
        );
        assert_eq!(stats_when(Locale::En, 1, 8), "Monday 8am");
        assert_eq!(stats_when(Locale::En, 4, 21), "Thursday 9pm");
        assert_eq!(stats_when(Locale::Pl, 0, 0), "Niedziela 0:00");
        assert_eq!(
            stats_busiest(Locale::Pl, 1, 8),
            "Najwięcej słuchasz: poniedziałek 8:00"
        );
        assert_eq!(stats_busiest(Locale::En, 1, 8), "Busiest hour: Monday 8am");
        assert_eq!(
            stats_cell_label(Locale::En, 1, 8, 0),
            "Monday 8am: no plays"
        );
        assert_eq!(
            stats_clock_caption(Locale::En, 11, 19, true, false),
            "11 plays · 57.9% of all plays · busiest · click for tracks"
        );
        for (n, s) in [
            (2, "2nd play"),
            (11, "11th play"),
            (21, "21st play"),
            (112, "112th play"),
            (45, "45th play"),
        ] {
            assert_eq!(stats_nth_play(Locale::En, n), s);
        }
        assert_eq!(stats_nth_play(Locale::Pl, 45), "45. odtworzenie");
        assert_eq!(stats_hour(Locale::En, 0), "12am");
        assert_eq!(stats_hour(Locale::En, 12), "12pm");
        assert_eq!(stats_play_core(Locale::En, 10), "Play these 10");
        assert_eq!(stats_play_core(Locale::En, 250), "Play the top 100");
        assert_eq!(
            stats_since(Locale::En, "2026-11-26T09:34:33.746Z").as_deref(),
            Some("Since November 2026")
        );
        assert_eq!(stats_since(Locale::En, "garbage"), None);
        assert_eq!(
            stats_never_played(Locale::En, 887),
            "887 tracks never played"
        );
        assert_eq!(
            stats_never_played(Locale::Pl, 887),
            "887 utworów nigdy nieodtworzonych"
        );
        assert_eq!(
            stats_decades_line(Locale::En, 2000, Some(1990)),
            "Most albums: 00s · least played: 90s"
        );
        assert_eq!(
            stats_podcast_lines(Locale::En, 1, 0, 49),
            ["1 subscription", "49 unplayed episodes"]
        );
        assert!(stats_podcast_lines(Locale::En, 0, 0, 0).is_empty());
    }
}
