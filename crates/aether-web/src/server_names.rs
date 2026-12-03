//! Polish names for the mixes and mood stations the server names in English (M12): the server's
//! names are fixed English strings (upstream's), so each is looked up by its exact text. Anything
//! not listed (a new mix, a genre or an artist inside a name) is shown as received.

use crate::i18n::{self, Locale};

/// Fixed mix and station names and descriptions: (English as the server sends it, Polish).
const FIXED: &[(&str, &str)] = &[
    // Recipe mixes.
    ("Party Playlist", "Imprezowa playlista"),
    (
        "High energy dance, EDM, and pop hits",
        "Energiczne hity taneczne, EDM i pop",
    ),
    ("Workout Mix", "Mix na trening"),
    (
        "High energy tracks to power your workout",
        "Energiczne utwory, które napędzą trening",
    ),
    ("Focus Mix", "Mix do skupienia"),
    (
        "Concentration music for deep work",
        "Muzyka do skupienia przy wymagającej pracy",
    ),
    ("Chill Mix", "Mix na luzie"),
    (
        "Relax and unwind with mellow vibes",
        "Odpręż się przy spokojnych dźwiękach",
    ),
    ("High Energy", "Pełna energia"),
    (
        "Fast-paced tracks to get you moving",
        "Szybkie utwory, które poderwą cię do ruchu",
    ),
    ("Happy Vibes", "Dobre wibracje"),
    (
        "Feel-good tracks to brighten your day",
        "Pogodne utwory na lepszy dzień",
    ),
    ("Melancholy", "Melancholia"),
    (
        "Introspective tracks for reflective moments",
        "Utwory na chwile zadumy",
    ),
    ("Dance Floor", "Parkiet"),
    (
        "High danceability tracks with perfect tempo",
        "Taneczne utwory w idealnym tempie",
    ),
    ("Acoustic Afternoon", "Akustyczne popołudnie"),
    (
        "Stripped-down, organic sounds",
        "Surowe, naturalne brzmienia",
    ),
    ("Instrumental Focus", "Instrumentalne skupienie"),
    (
        "No vocals, pure concentration",
        "Bez wokalu, czyste skupienie",
    ),
    ("Road Trip", "W trasie"),
    (
        "Perfect soundtrack for the open road",
        "Idealna ścieżka dźwiękowa na drogę",
    ),
    ("Sad Girl Sundays", "Smutne niedziele"),
    (
        "Melancholic introspection and feelings",
        "Melancholijna zaduma i uczucia",
    ),
    ("Main Character Energy", "Energia głównego bohatera"),
    (
        "You're the protagonist today",
        "Dziś to ty grasz główną rolę",
    ),
    ("Villain Era", "Era złoczyńcy"),
    ("Embrace your dark side", "Poczuj swoją ciemną stronę"),
    ("Hot Girl Walk", "Spacer pewności siebie"),
    (
        "Confidence boost for your walk",
        "Zastrzyk pewności siebie na spacer",
    ),
    ("Rage Cleaning", "Sprzątanie ze złością"),
    (
        "Aggressive productivity fuel",
        "Agresywne paliwo do działania",
    ),
    ("Golden Hour", "Złota godzina"),
    ("Warm sunset vibes", "Ciepły klimat zachodu słońca"),
    ("Shower Karaoke", "Karaoke pod prysznicem"),
    (
        "Belters you can't help but sing",
        "Utwory, których nie da się nie śpiewać",
    ),
    ("In My Feelings", "Na emocjach"),
    ("Let it all out", "Wyrzuć to z siebie"),
    ("Coffee Shop Vibes", "Klimat kawiarni"),
    ("Cozy background music", "Przytulna muzyka w tle"),
    ("Romanticize Your Life", "Romantyzuj swoje życie"),
    (
        "Make every moment aesthetic",
        "Niech każda chwila będzie piękna",
    ),
    ("That Girl Era", "Era lepszej wersji siebie"),
    (
        "Self-improvement mode activated",
        "Tryb samorozwoju włączony",
    ),
    ("Unhinged", "Bez hamulców"),
    ("Embrace the chaos", "Daj się ponieść chaosowi"),
    ("Sleep", "Sen"),
    (
        "Slow, quiet tracks to drift off to",
        "Wolne, ciche utwory do zasypiania",
    ),
    ("Summer", "Lato"),
    (
        "Sunny, carefree tracks for warm days",
        "Słoneczne, beztroskie utwory na ciepłe dni",
    ),
    ("Epic", "Epicko"),
    (
        "Big, soaring tracks that feel like a movie",
        "Wielkie, porywające utwory jak z filmu",
    ),
    ("Dreamy", "Marzycielsko"),
    (
        "Hazy, floating tracks to get lost in",
        "Mgliste, płynące utwory, w których można się zatracić",
    ),
    ("Nostalgic", "Nostalgia"),
    (
        "Tracks that take you back",
        "Utwory, które przenoszą w przeszłość",
    ),
    ("Sunday Morning", "Niedzielny poranek"),
    (
        "Peaceful tunes for a lazy Sunday",
        "Spokojne melodie na leniwą niedzielę",
    ),
    ("Monday Motivation", "Poniedziałkowa motywacja"),
    ("Start your week with energy", "Zacznij tydzień z energią"),
    // Generated mixes.
    ("Your Top 20", "Twoje top 20"),
    (
        "Your most played tracks",
        "Utwory, których słuchasz najczęściej",
    ),
    ("Rediscover", "Odkryj na nowo"),
    (
        "Hidden gems you rarely play",
        "Perełki, których rzadko słuchasz",
    ),
    ("Random Discovery", "Losowe odkrycia"),
    (
        "Random albums to explore today",
        "Losowe albumy do odkrycia na dziś",
    ),
    ("Deep Cuts", "Mniej znane utwory"),
    (
        "Hidden gems waiting to be discovered",
        "Perełki czekające na odkrycie",
    ),
    ("Key Journey", "Podróż przez tonacje"),
    (
        "Harmonic progression through your library",
        "Harmoniczna podróż przez twoją bibliotekę",
    ),
    ("Tempo Flow", "Płynne tempo"),
    (
        "An energy journey through BPM",
        "Podróż przez energię i tempo",
    ),
    ("Vocal Detox", "Odpoczynek od wokalu"),
    ("Pure instrumental escape", "Czysto instrumentalna ucieczka"),
    ("Minor Key Mondays", "Poniedziałki w molu"),
    (
        "All minor key bangers",
        "Same mocne utwory w tonacji molowej",
    ),
    ("Late Night", "Późną nocą"),
    (
        "The songs you play after dark",
        "Utwory, których słuchasz po zmroku",
    ),
    ("Midnight Drive", "Nocna jazda"),
    (
        "Your night songs that keep a steady pace",
        "Twoje nocne utwory w równym tempie",
    ),
    (
        "Similar artists you might enjoy",
        "Podobni wykonawcy, którzy mogą ci się spodobać",
    ),
    // Mood stations (names; their subtitles are put together from [`PARTS`]).
    ("Calm", "Spokój"),
    ("Energy", "Energia"),
    ("Intense", "Intensywnie"),
    ("Happy", "Radośnie"),
    ("Focus: Calm", "Skupienie: spokój"),
    ("Focus: Energy", "Skupienie: energia"),
    ("Feel-good", "Dobry nastrój"),
    ("Romantic", "Romantycznie"),
    ("Wildcard", "Niespodzianka"),
    (
        "The songs you play after dark, and songs like them",
        "Utwory, których słuchasz po zmroku, i podobne",
    ),
    ("Songs with no mood tag", "Utwory bez etykiety nastroju"),
];

/// The words a station subtitle is made of ("Calm, dreamy, low energy"), lower case.
const PARTS: &[(&str, &str)] = &[
    ("happy", "radosne"),
    ("fun quirky", "zabawne"),
    ("uplifting", "podnoszące na duchu"),
    ("sad", "smutne"),
    ("nostalgic", "nostalgiczne"),
    ("dark", "mroczne"),
    ("trippy", "psychodeliczne"),
    ("calm", "spokojne"),
    ("dreamy", "marzycielskie"),
    ("energetic", "energiczne"),
    ("aggressive", "agresywne"),
    ("epic", "epickie"),
    ("party", "imprezowe"),
    ("groovy", "z groove'em"),
    ("romantic", "romantyczne"),
    ("sexy", "zmysłowe"),
    ("summer", "letnie"),
    ("night", "nocne"),
    ("driving", "do jazdy"),
    ("workout", "na trening"),
    ("focus", "do skupienia"),
    ("sleep", "do snu"),
    ("low energy", "mało energii"),
    ("high energy", "dużo energii"),
];

/// The five mood-mixer buckets (`mood_mix.rs`): (English, Polish adjective, Polish noun phrase).
const BUCKETS: &[(&str, &str)] = &[
    ("Upbeat", "radosny"),
    ("Melancholic", "melancholijny"),
    ("Calm", "spokojny"),
    ("Intense", "intensywny"),
    ("Energetic", "energiczny"),
];

fn fixed(text: &str) -> Option<&'static str> {
    FIXED.iter().find(|(en, _)| *en == text).map(|(_, pl)| *pl)
}

fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn subtitle(text: &str) -> Option<String> {
    let parts = text
        .split(", ")
        .map(|p| {
            let p = p.to_lowercase();
            PARTS.iter().find(|(en, _)| *en == p).map(|(_, pl)| *pl)
        })
        .collect::<Option<Vec<_>>>()?;
    Some(upper_first(&parts.join(", ")))
}

fn bucket(name: &str) -> Option<&'static str> {
    BUCKETS
        .iter()
        .find(|(en, _)| *en == name)
        .map(|(_, pl)| *pl)
}

fn patterned(text: &str) -> Option<String> {
    if let Some(inner) = text
        .strip_prefix("Your ")
        .and_then(|t| t.strip_suffix(" Mix"))
    {
        if let Some(b) = bucket(inner) {
            return Some(format!("Twój {b} mix"));
        }
        if let Some(d) = inner.strip_suffix('s').and_then(|d| d.parse::<i32>().ok()) {
            return Some(format!("Twoje {}", i18n::decade_name(Locale::Pl, d)));
        }
        return Some(format!("Twój mix: {inner}"));
    }
    if let Some(b) = text.strip_suffix(" Mix").and_then(bucket) {
        return Some(format!("Mix: {b}"));
    }
    if let Some(d) = text
        .strip_prefix("Random picks from the ")
        .and_then(|t| t.strip_suffix('s'))
        .and_then(|d| d.parse::<i32>().ok())
    {
        return Some(format!(
            "Losowe utwory: {}",
            i18n::decade_name(Locale::Pl, d)
        ));
    }
    if let Some(g) = text
        .strip_prefix("Random ")
        .and_then(|t| t.strip_suffix(" picks"))
    {
        return Some(format!("Losowe utwory: {g}"));
    }
    if let Some(name) = text.strip_prefix("More Like ") {
        return Some(format!("Więcej w stylu: {name}"));
    }
    for (prefix, pl) in [
        ("Based on your ", "Na podstawie twoich upodobań: "),
        ("Tracks that match your ", "Utwory w klimacie: "),
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            let word = rest.split(' ').next()?;
            let b = bucket(&upper_first(word))?;
            return Some(format!("{pl}{b}"));
        }
    }
    None
}

/// A mix's or station's name or description, in `locale`.
pub fn server_text(locale: Locale, text: &str) -> String {
    match locale {
        Locale::En => text.to_owned(),
        Locale::Pl => fixed(text)
            .map(str::to_owned)
            .or_else(|| subtitle(text))
            .or_else(|| patterned(text))
            .unwrap_or_else(|| text.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pl(text: &str) -> String {
        server_text(Locale::Pl, text)
    }

    #[test]
    fn english_stays_as_received() {
        assert_eq!(server_text(Locale::En, "Vocal Detox"), "Vocal Detox");
    }

    #[test]
    fn fixed_names_and_descriptions() {
        assert_eq!(pl("Vocal Detox"), "Odpoczynek od wokalu");
        assert_eq!(pl("Melancholy"), "Melancholia");
        assert_eq!(pl("Songs with no mood tag"), "Utwory bez etykiety nastroju");
    }

    #[test]
    fn station_subtitles_are_put_together() {
        assert_eq!(
            pl("Calm, dreamy, low energy"),
            "Spokojne, marzycielskie, mało energii"
        );
        assert_eq!(
            pl("Aggressive, dark, fun quirky"),
            "Agresywne, mroczne, zabawne"
        );
        // One unknown word: the whole line is shown as received.
        assert_eq!(pl("Calm, brand new"), "Calm, brand new");
    }

    #[test]
    fn generated_names() {
        assert_eq!(pl("Your Upbeat Mix"), "Twój radosny mix");
        assert_eq!(pl("Calm Mix"), "Mix: spokojny");
        assert_eq!(
            pl("Based on your melancholic preferences"),
            "Na podstawie twoich upodobań: melancholijny"
        );
        assert_eq!(
            pl("Tracks that match your energetic vibe"),
            "Utwory w klimacie: energiczny"
        );
        assert_eq!(pl("Your Death Metal Mix"), "Twój mix: Death Metal");
        assert_eq!(pl("Random Death Metal picks"), "Losowe utwory: Death Metal");
        assert_eq!(pl("More Like Bathory"), "Więcej w stylu: Bathory");
        assert!(pl("Your 1990s Mix").starts_with("Twoje "));
        assert!(pl("Random picks from the 1990s").starts_with("Losowe utwory: "));
        assert_eq!(pl("Something New"), "Something New");
    }

    #[test]
    fn every_entry_is_unique_and_sentence_case() {
        for (i, (en, pl)) in FIXED.iter().enumerate() {
            assert!(FIXED[i + 1..].iter().all(|(e, _)| e != en), "{en}");
            assert!(pl.chars().next().is_some_and(char::is_uppercase), "{pl}");
        }
    }
}
