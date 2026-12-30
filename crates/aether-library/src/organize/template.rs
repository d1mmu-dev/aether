//! The organizer's folder pattern (D-414): a beets-style template such as
//! `$albumartist/$album ($year)/$track $title`, parsed once into a [`Template`].
//!
//! - `/` separates folders; the last part is the file name (the extension is added).
//! - `$name` or `${name}` is a variable ([`Var`]); `$$` is a literal `$`. An unknown name is an
//!   error.
//! - A `( … )` or `[ … ]` group holding variables that all come out empty is dropped together
//!   with one adjacent space, so an album without a year gives `Album`, not `Album ()`.
//!
//! Rendering returns raw component strings; [`super::paths`] sanitizes them.

use std::fmt;

/// The pattern used when none is saved.
pub const DEFAULT_TEMPLATE: &str = "$albumartist/$album ($year)/$track $title";
/// The pattern for compilations when none is saved (beets' `comp:` path).
pub const DEFAULT_COMPILATION_TEMPLATE: &str =
    "Various Artists/$album ($year)/$track $artist - $title";
/// The longest pattern, in bytes.
const MAX_LEN: usize = 500;

/// A variable a pattern can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Var {
    AlbumArtist,
    Artist,
    Album,
    Year,
    Title,
    /// Two digits, `D-NN` when the album has more than one disc.
    Track,
    Disc,
    DiscTotal,
    TrackTotal,
}

impl Var {
    pub const ALL: [Var; 9] = [
        Var::AlbumArtist,
        Var::Artist,
        Var::Album,
        Var::Year,
        Var::Title,
        Var::Track,
        Var::Disc,
        Var::DiscTotal,
        Var::TrackTotal,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Var::AlbumArtist => "albumartist",
            Var::Artist => "artist",
            Var::Album => "album",
            Var::Year => "year",
            Var::Title => "title",
            Var::Track => "track",
            Var::Disc => "disc",
            Var::DiscTotal => "disctotal",
            Var::TrackTotal => "tracktotal",
        }
    }

    fn from_name(name: &str) -> Option<Var> {
        Var::ALL.into_iter().find(|v| v.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateError {
    #[error("The pattern is empty")]
    Empty,
    #[error("The pattern is longer than {MAX_LEN} characters")]
    TooLong,
    #[error("The pattern has an empty folder name (a slash at the start or end, or two in a row)")]
    EmptyFolder,
    #[error("Unknown variable ${0}")]
    UnknownVar(String),
    #[error("A $ must be followed by a variable name (use $$ for a dollar sign)")]
    BareDollar,
    #[error("The file name needs at least one variable, such as $title")]
    NoFileVar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Text(String),
    Var(Var),
    /// Brackets around pieces that hold at least one variable.
    Group(char, Vec<Piece>, char),
}

/// A parsed pattern: one list of pieces per path component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    source: String,
    parts: Vec<Vec<Piece>>,
}

impl fmt::Display for Template {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.source)
    }
}

impl std::str::FromStr for Template {
    type Err = TemplateError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Template::parse(s)
    }
}

fn has_var(pieces: &[Piece]) -> bool {
    pieces.iter().any(|p| !matches!(p, Piece::Text(_)))
}

fn push_text(out: &mut Vec<Piece>, s: &str) {
    if let Some(Piece::Text(t)) = out.last_mut() {
        t.push_str(s);
    } else if !s.is_empty() {
        out.push(Piece::Text(s.to_string()));
    }
}

/// Pieces of one component. Groups do not nest: inside one, brackets are plain text.
fn parse_part(s: &str, groups: bool) -> Result<Vec<Piece>, TemplateError> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        match c {
            '$' => {
                if let Some(r) = after.strip_prefix('$') {
                    push_text(&mut out, "$");
                    rest = r;
                    continue;
                }
                let (name, r) = match after.strip_prefix('{') {
                    Some(inner) => {
                        let end = inner.find('}').ok_or(TemplateError::BareDollar)?;
                        (&inner[..end], &inner[end + 1..])
                    }
                    None => {
                        let end = after
                            .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                            .unwrap_or(after.len());
                        (&after[..end], &after[end..])
                    }
                };
                if name.is_empty() {
                    return Err(TemplateError::BareDollar);
                }
                let var = Var::from_name(name)
                    .ok_or_else(|| TemplateError::UnknownVar(name.to_string()))?;
                out.push(Piece::Var(var));
                rest = r;
            }
            '(' | '[' if groups => {
                let close = if c == '(' { ')' } else { ']' };
                match after.find(close) {
                    Some(end) => {
                        let inner = parse_part(&after[..end], false)?;
                        if has_var(&inner) {
                            out.push(Piece::Group(c, inner, close));
                        } else {
                            push_text(&mut out, &rest[..c.len_utf8() + end + 1]);
                        }
                        rest = &after[end + 1..];
                    }
                    None => {
                        push_text(&mut out, &rest[..c.len_utf8()]);
                        rest = after;
                    }
                }
            }
            _ => {
                push_text(&mut out, &rest[..c.len_utf8()]);
                rest = after;
            }
        }
    }
    Ok(out)
}

impl Template {
    pub fn parse(s: &str) -> Result<Template, TemplateError> {
        let source = s.trim();
        if source.is_empty() {
            return Err(TemplateError::Empty);
        }
        if source.len() > MAX_LEN {
            return Err(TemplateError::TooLong);
        }
        let parts = source
            .split('/')
            .map(|part| {
                if part.trim().is_empty() {
                    Err(TemplateError::EmptyFolder)
                } else {
                    parse_part(part, true)
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        if !parts.last().is_some_and(|p| has_var(p)) {
            return Err(TemplateError::NoFileVar);
        }
        Ok(Template {
            source: source.to_string(),
            parts,
        })
    }

    /// `s` parsed, or `default` when `s` is absent or blank.
    pub fn parse_or(s: Option<&str>, default: &str) -> Result<Template, TemplateError> {
        match s.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => Template::parse(s),
            None => Template::parse(default),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// One raw string per component; `value` gives each variable's text (empty when unknown).
    pub fn render(&self, value: impl Fn(Var) -> String) -> Vec<String> {
        self.parts
            .iter()
            .map(|pieces| {
                let mut out = String::new();
                let mut skip_space = false;
                for piece in pieces {
                    let text = match piece {
                        Piece::Text(t) => t.clone(),
                        Piece::Var(v) => value(*v),
                        Piece::Group(open, inner, close) => {
                            let vars: Vec<String> = inner
                                .iter()
                                .filter_map(|p| match p {
                                    Piece::Var(v) => Some(value(*v)),
                                    _ => None,
                                })
                                .collect();
                            if vars.iter().all(String::is_empty) {
                                // Dropped, with one adjacent space.
                                if out.ends_with(' ') {
                                    out.pop();
                                } else {
                                    skip_space = true;
                                }
                                continue;
                            }
                            let mut s = open.to_string();
                            for p in inner {
                                match p {
                                    Piece::Text(t) => s.push_str(t),
                                    Piece::Var(v) => s.push_str(&value(*v)),
                                    Piece::Group(..) => {}
                                }
                            }
                            s.push(*close);
                            s
                        }
                    };
                    let text = match text.strip_prefix(' ') {
                        Some(t) if skip_space => t.to_string(),
                        _ => text,
                    };
                    if !text.is_empty() {
                        skip_space = false;
                    }
                    out.push_str(&text);
                }
                out
            })
            .collect()
    }
}

/// The two saved patterns: one for ordinary albums, one for compilations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Templates {
    pub album: Template,
    pub compilation: Template,
}

impl Default for Templates {
    fn default() -> Self {
        Self {
            album: Template::parse(DEFAULT_TEMPLATE).expect("default pattern"),
            compilation: Template::parse(DEFAULT_COMPILATION_TEMPLATE)
                .expect("default compilation pattern"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(t: &str, value: impl Fn(Var) -> &'static str) -> Vec<String> {
        Template::parse(t).unwrap().render(|v| value(v).to_string())
    }

    fn vals(v: Var) -> &'static str {
        match v {
            Var::AlbumArtist => "Bathory",
            Var::Artist => "Quorthon",
            Var::Album => "Hammerheart",
            Var::Year => "1990",
            Var::Title => "Shores in Flames",
            Var::Track => "01",
            Var::Disc => "1",
            Var::DiscTotal => "1",
            Var::TrackTotal => "",
        }
    }

    #[test]
    fn every_variable_renders() {
        let all = Var::ALL
            .iter()
            .map(|v| format!("${}", v.name()))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            render(&all, vals),
            ["Bathory Quorthon Hammerheart 1990 Shores in Flames 01 1 1 "]
        );
        assert_eq!(render("${album}x/$$$track", vals), ["Hammerheartx", "$01"]);
    }

    #[test]
    fn default_pattern() {
        assert_eq!(
            render(DEFAULT_TEMPLATE, vals),
            ["Bathory", "Hammerheart (1990)", "01 Shores in Flames"]
        );
    }

    #[test]
    fn an_empty_group_goes_with_one_space() {
        let no_year = |v| if v == Var::Year { "" } else { vals(v) };
        assert_eq!(render("$album ($year)", no_year), ["Hammerheart"]);
        assert_eq!(render("[$year] $album", no_year), ["Hammerheart"]);
        assert_eq!(render("$album [$year] - x", no_year), ["Hammerheart - x"]);
        assert_eq!(
            render("$album ($year, $tracktotal)", no_year),
            ["Hammerheart"]
        );
        // Some value present: the group stays whole.
        assert_eq!(
            render("$album ($year, $tracktotal)", vals),
            ["Hammerheart (1990, )"]
        );
        // Brackets without a variable are text.
        assert_eq!(render("$album (live)", no_year), ["Hammerheart (live)"]);
        assert_eq!(render("$album (x", no_year), ["Hammerheart (x"]);
    }

    #[test]
    fn invalid_patterns() {
        let err = |s: &str| Template::parse(s).unwrap_err();
        assert_eq!(
            err("$albumartist/$genre"),
            TemplateError::UnknownVar("genre".into())
        );
        assert_eq!(
            err("$album/${nope}"),
            TemplateError::UnknownVar("nope".into())
        );
        assert_eq!(err("$album/$ x"), TemplateError::BareDollar);
        assert_eq!(err("$album/${title"), TemplateError::BareDollar);
        assert_eq!(err("  "), TemplateError::Empty);
        assert_eq!(err("/$title"), TemplateError::EmptyFolder);
        assert_eq!(err("$album//$title"), TemplateError::EmptyFolder);
        assert_eq!(err("$album/$title/"), TemplateError::EmptyFolder);
        assert_eq!(err("$album/cover"), TemplateError::NoFileVar);
        assert_eq!(err(&"$title".repeat(100)), TemplateError::TooLong);
        assert_eq!(err("$album/$genre").to_string(), "Unknown variable $genre");
    }

    #[test]
    fn blank_means_default() {
        let t = Template::parse_or(Some("  "), DEFAULT_TEMPLATE).unwrap();
        assert_eq!(t.as_str(), DEFAULT_TEMPLATE);
        let t = Template::parse_or(Some(" $title "), DEFAULT_TEMPLATE).unwrap();
        assert_eq!(t.to_string(), "$title");
        assert!(Template::parse_or(Some("$x"), DEFAULT_TEMPLATE).is_err());
    }
}
