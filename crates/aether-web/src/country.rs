//! The podcast chart countries (upstream `PodcastsSection.tsx`): one shared code list and its
//! labels. In the browser the names come from `Intl.DisplayNames` in the interface language;
//! during SSR, or when the browser cannot name them, the label is the uppercase code.

use crate::i18n::Locale;
use std::cell::RefCell;
use std::rc::Rc;
use vertigo::JsJson;

/// ISO 3166-1 alpha-2, copied from upstream; Apple answers an empty chart for a country it has no
/// store in.
pub const CODES: &str = "ad ae af ag ai al am ao aq ar as at au aw ax az ba bb bd be bf bg bh bi bj bl bm bn bo bq br bs bt bv bw by bz ca cc cd cf cg ch ci ck cl cm cn co cr cu cv cw cx cy cz de dj dk dm do dz ec ee eg eh er es et fi fj fk fm fo fr ga gb gd ge gf gg gh gi gl gm gn gp gq gr gs gt gu gw gy hk hm hn hr ht hu id ie il im in io iq ir is it je jm jo jp ke kg kh ki km kn kp kr kw ky kz la lb lc li lk lr ls lt lu lv ly ma mc md me mf mg mh mk ml mm mn mo mp mq mr ms mt mu mv mw mx my mz na nc ne nf ng ni nl no np nr nu nz om pa pe pf pg ph pk pl pm pn pr ps pt pw py qa re ro rs ru rw sa sb sc sd se sg sh si sj sk sl sm sn so sr ss st sv sx sy sz tc td tf tg th tj tk tl tm tn to tr tt tv tw tz ua ug um us uy uz va vc ve vg vi vn vu wf ws ye yt za zm zw";

/// The server's default when nothing was chosen.
pub const DEFAULT: &str = "us";

/// One choice of the select: the stored (lowercase) code and its displayed name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Country {
    pub code: String,
    pub label: String,
}

pub fn codes() -> impl Iterator<Item = &'static str> {
    CODES.split(' ')
}

fn coded(code: &str) -> Country {
    Country {
        code: code.to_owned(),
        label: code.to_uppercase(),
    }
}

/// Every country labelled with its uppercase code (SSR, or a browser without region names).
pub fn fallback() -> Vec<Country> {
    codes().map(coded).collect()
}

/// Polish letters that follow their base letter in the Polish alphabet.
const POLISH_LETTERS: &str = "ąćęłńóśźż";

/// A collation key close enough to `localeCompare` for country names: case and accents fold to the
/// base letter, except that in Polish `ą ć ę ł ń ó ś ź ż` sort right after their base letter.
fn sort_key(locale: Locale, label: &str) -> Vec<(char, bool)> {
    use unicode_normalization::UnicodeNormalization;
    let mut key = Vec::with_capacity(label.len());
    for ch in label.chars().flat_map(char::to_lowercase) {
        let polish = locale == Locale::Pl && POLISH_LETTERS.contains(ch);
        let base = match ch {
            'ł' => 'l',
            'ø' => 'o',
            'đ' => 'd',
            _ => ch.nfd().next().unwrap_or(ch),
        };
        key.push((base, polish));
    }
    key
}

/// Every country with the browser's `names` (in [`CODES`] order); a missing or blank name falls back
/// to the uppercase code, and a reply of the wrong length is not used at all. Sorted by the
/// displayed name.
pub fn labelled(locale: Locale, names: &[String]) -> Vec<Country> {
    let mut list = fallback();
    if names.len() == list.len() {
        for (country, name) in list.iter_mut().zip(names) {
            let name = name.trim();
            if !name.is_empty() {
                country.label = name.to_owned();
            }
        }
    }
    list.sort_by_cached_key(|c| (sort_key(locale, &c.label), c.label.clone(), c.code.clone()));
    list
}

/// `options` with `current` added when it is a stored code missing from the list, so the select can
/// always show what the server has.
pub fn with_current(options: &[Country], current: &str) -> Vec<Country> {
    let mut list = options.to_vec();
    if !current.is_empty() && !list.iter().any(|c| c.code == current) {
        list.push(coded(current));
    }
    list
}

/// The constant expression evaluated in the browser: the region names of [`CODES`] in `locale`, or
/// `null` when the browser has no `Intl.DisplayNames`. Built only from the fixed code list and the
/// locale's own identifier, never from user input.
pub fn names_script(locale: Locale) -> String {
    format!(
        "(() => {{ try {{ const names = new Intl.DisplayNames([\"{}\"], {{ type: \"region\" }}); \
         return \"{CODES}\".split(\" \").map((c) => names.of(c.toUpperCase()) || \"\"); }} \
         catch (e) {{ return null; }} }})()",
        locale.id()
    )
}

/// The browser's answer to [`names_script`]: one string per code, else nothing usable.
pub fn parse_names(reply: &JsJson) -> Option<Vec<String>> {
    let JsJson::List(items) = reply else {
        return None;
    };
    items
        .iter()
        .map(|item| match item {
            JsJson::String(name) => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// The choices in `locale`: browser names when available (asked once per language), otherwise
/// [`fallback`].
pub fn options(locale: Locale) -> Rc<Vec<Country>> {
    thread_local! {
        static NAMED: RefCell<Vec<(Locale, Rc<Vec<Country>>)>> = const { RefCell::new(Vec::new()) };
    }
    if !vertigo::get_driver().is_browser() {
        return Rc::new(fallback());
    }
    if let Some(hit) = NAMED.with_borrow(|named| {
        named
            .iter()
            .find(|(l, _)| *l == locale)
            .map(|(_, list)| list.clone())
    }) {
        return hit;
    }
    let reply = vertigo::js! { window.eval(names_script(locale)) };
    let list = Rc::new(match parse_names(&reply) {
        Some(names) => labelled(locale, &names),
        None => fallback(),
    });
    NAMED.with_borrow_mut(|named| named.push((locale, list.clone())));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes_of(list: &[Country]) -> Vec<&str> {
        list.iter().map(|c| c.code.as_str()).collect()
    }

    #[test]
    fn the_code_list_is_upstreams_two_letter_list_without_duplicates() {
        let all: Vec<&str> = codes().collect();
        assert_eq!(all.len(), 249);
        assert!(
            all.iter()
                .all(|c| c.len() == 2 && c.chars().all(|ch| ch.is_ascii_lowercase()))
        );
        let mut unique = all.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
        for code in ["us", "pl", "gb", "de", "ax"] {
            assert!(all.contains(&code), "{code}");
        }
    }

    #[test]
    fn fallback_labels_are_uppercase_codes_in_order() {
        let list = fallback();
        assert_eq!(list.len(), 249);
        assert_eq!(
            list[0],
            Country {
                code: "ad".into(),
                label: "AD".into()
            }
        );
        assert!(list.iter().all(|c| c.label == c.code.to_uppercase()));
        assert!(list.windows(2).all(|w| w[0].label < w[1].label));
    }

    fn names(pairs: &[(&str, &str)]) -> Vec<String> {
        codes()
            .map(|code| {
                pairs
                    .iter()
                    .find(|(c, _)| *c == code)
                    .map(|(_, n)| (*n).to_owned())
                    .unwrap_or_default()
            })
            .collect()
    }

    #[test]
    fn browser_names_are_sorted_by_label_with_accents_folded_in_english() {
        let list = labelled(
            Locale::En,
            &names(&[
                ("al", "Albania"),
                ("ax", "Åland Islands"),
                ("af", "Afghanistan"),
            ]),
        );
        assert_eq!(list.len(), 249);
        let named: Vec<&str> = list
            .iter()
            .filter(|c| c.label != c.code.to_uppercase())
            .map(|c| c.code.as_str())
            .collect();
        assert_eq!(named, ["af", "ax", "al"]);
    }

    #[test]
    fn polish_letters_sort_after_their_base_letter() {
        let list = labelled(
            Locale::Pl,
            &names(&[
                ("lv", "Łotwa"),
                ("lt", "Litwa"),
                ("lu", "Luksemburg"),
                ("se", "Szwecja"),
                ("ch", "Szwajcaria"),
                ("sv", "Salwador"),
                ("lc", "Saint Lucia"),
            ]),
        );
        let named: Vec<&str> = list
            .iter()
            .filter(|c| c.label != c.code.to_uppercase())
            .map(|c| c.code.as_str())
            .collect();
        assert_eq!(named, ["lt", "lu", "lv", "lc", "sv", "ch", "se"]);
        // Ł is its own letter in Polish but folds to L in English.
        let en = labelled(Locale::En, &names(&[("lv", "Łotwa"), ("lu", "Luksemburg")]));
        let named: Vec<&str> = en
            .iter()
            .filter(|c| c.label != c.code.to_uppercase())
            .map(|c| c.code.as_str())
            .collect();
        assert_eq!(named, ["lv", "lu"]);
    }

    #[test]
    fn missing_blank_or_misaligned_names_fall_back_to_the_code() {
        let mut given = names(&[("pl", "Polska")]);
        given[0] = "   ".into();
        let list = labelled(Locale::Pl, &given);
        let pl = list.iter().find(|c| c.code == "pl").unwrap();
        assert_eq!(pl.label, "Polska");
        let ad = list.iter().find(|c| c.code == "ad").unwrap();
        assert_eq!(ad.label, "AD");
        // A reply of the wrong length is not trusted at all.
        let short = vec!["Andora".to_owned()];
        assert_eq!(labelled(Locale::Pl, &short), fallback());
    }

    #[test]
    fn a_stored_code_outside_the_list_is_still_offered() {
        let list = fallback();
        assert_eq!(with_current(&list, "pl"), list);
        let more = with_current(&list, "xk");
        assert_eq!(more.len(), 250);
        assert!(more.contains(&Country {
            code: "xk".into(),
            label: "XK".into()
        }));
        assert_eq!(codes_of(&with_current(&list, "")), codes_of(&list));
    }

    #[test]
    fn the_browser_script_names_every_code_in_the_interface_language() {
        let pl = names_script(Locale::Pl);
        assert!(pl.contains("new Intl.DisplayNames([\"pl\"]"), "{pl}");
        assert!(pl.contains(CODES));
        assert!(pl.contains("catch"));
        assert!(names_script(Locale::En).contains("([\"en\"]"));
    }

    #[test]
    fn the_browser_reply_is_used_only_as_a_list_of_strings() {
        let reply = JsJson::List(vec![
            JsJson::String("Andora".into()),
            JsJson::String(String::new()),
        ]);
        assert_eq!(
            parse_names(&reply),
            Some(vec!["Andora".to_owned(), String::new()])
        );
        assert_eq!(parse_names(&JsJson::Null), None);
        assert_eq!(parse_names(&JsJson::List(vec![JsJson::Null])), None);
    }

    #[test]
    fn outside_a_browser_the_options_are_the_code_fallback() {
        assert_eq!(*options(Locale::Pl), fallback());
        assert_eq!(*options(Locale::En), fallback());
    }
}
