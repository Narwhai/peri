//! Song and album attributes a view can filter, sort and group on.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::library::Track;
use crate::credits::Role;

/// What a view lists: songs, or albums built from them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Songs,
    Albums,
}

/// A row a view can filter, sort and group: a song or an album.
pub trait Record {
    fn value(&self, p: Property) -> Value;
    /// Whether every word of `query` (lowercased) appears in the record's searchable text.
    fn matches(&self, query: &str) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Property {
    Custom(crate::properties::Field),
    Title,
    Artist,
    Featured,
    AlbumArtist,
    Album,
    Genre,
    Year,
    /// The primary type and any others: "Album", "Remix".
    ReleaseType,
    ReleaseCountry,
    /// This edition's own date.
    ReleaseDate,
    /// When the release first came out, in any edition.
    OriginalReleaseDate,
    /// Official, bootleg, promotion…
    ReleaseStatus,
    Composer,
    Lyricist,
    Writer,
    Producer,
    Arranger,
    Conductor,
    Performer,
    Engineer,
    Mixer,
    Remixer,
    DjMixer,
    Label,
    Track,
    Disc,
    Duration,
    Format,
    Folder,
    Added,
    /// Albums only: how many songs.
    Tracks,
    /// How many times a song played; an album's songs' plays added up.
    Plays,
    /// When a song last played; an album's most recent.
    LastPlayed,
}

/// How a property's values compare, which decides the operators a filter offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// One piece of text.
    Text,
    /// Several pieces of text (artists, genres); a song groups under each.
    List,
    Number,
    /// Seconds, shown as m:ss.
    Duration,
    /// Seconds since the Unix epoch, shown as a date.
    Date,
    /// Seconds since midnight. No date or timezone.
    Time,
    /// Calendar date and wall time, to the minute. No timezone conversion.
    DateTime,
    /// Longer writing, line breaks and all. Searched and filtered by what it contains.
    Notes,
}

impl Kind {
    /// Parse the same numeric key for typed album values and their filters.
    pub fn parse_number(self, input: &str) -> Option<f64> {
        let v = input.trim();
        match self {
            Kind::Text | Kind::List | Kind::Notes => None,
            Kind::Number => v.parse::<f64>().ok().filter(|n| n.is_finite()),
            Kind::Duration => super::filter::parse_duration(v),
            Kind::Date => parse_date(v).map(|s| s as f64),
            Kind::Time => parse_time(v).map(|s| s as f64),
            Kind::DateTime => {
                let (date, time) = v.split_once([' ', 'T'])?;
                Some((parse_date(date)? + parse_time(time)?) as f64)
            }
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Kind::Text | Kind::List => "Value",
            Kind::Notes => "Write a note…",
            Kind::Number => "Number",
            Kind::Duration => "m:ss",
            Kind::Date => "YYYY-MM-DD",
            Kind::Time => "HH:MM",
            Kind::DateTime => "YYYY-MM-DD HH:MM",
        }
    }
}

/// A song's value for a property. Empty text and lists count as no value.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    None,
    Text(String),
    List(Vec<String>),
    Number(f64),
    /// A date from a tag, which may be only a year or a month.
    Date(PartialDate),
}

impl Property {
    pub const ALL: [Property; 32] = [
        Property::Title,
        Property::Artist,
        Property::Featured,
        Property::AlbumArtist,
        Property::Album,
        Property::Genre,
        Property::Year,
        Property::ReleaseType,
        Property::ReleaseCountry,
        Property::ReleaseDate,
        Property::OriginalReleaseDate,
        Property::ReleaseStatus,
        Property::Composer,
        Property::Lyricist,
        Property::Writer,
        Property::Producer,
        Property::Arranger,
        Property::Conductor,
        Property::Performer,
        Property::Engineer,
        Property::Mixer,
        Property::Remixer,
        Property::DjMixer,
        Property::Label,
        Property::Track,
        Property::Disc,
        Property::Duration,
        Property::Format,
        Property::Folder,
        Property::Added,
        Property::Plays,
        Property::LastPlayed,
    ];

    /// The properties a mode offers. Albums drop the per-song ones and add a track count;
    /// "Title" is the album's title there.
    pub fn for_mode(mode: Mode) -> &'static [Property] {
        const ALBUM: [Property; 30] = [
            Property::Title,
            Property::AlbumArtist,
            Property::Artist,
            Property::Featured,
            Property::Genre,
            Property::Year,
            Property::ReleaseType,
            Property::ReleaseCountry,
            Property::ReleaseDate,
            Property::OriginalReleaseDate,
            Property::ReleaseStatus,
            Property::Composer,
            Property::Lyricist,
            Property::Writer,
            Property::Producer,
            Property::Arranger,
            Property::Conductor,
            Property::Performer,
            Property::Engineer,
            Property::Mixer,
            Property::Remixer,
            Property::DjMixer,
            Property::Label,
            Property::Tracks,
            Property::Duration,
            Property::Format,
            Property::Folder,
            Property::Added,
            Property::Plays,
            Property::LastPlayed,
        ];
        match mode {
            Mode::Songs => &Property::ALL,
            Mode::Albums => &ALBUM,
        }
    }

    /// The credit role a property reads, for the credit properties.
    pub fn role(self) -> Option<Role> {
        Some(match self {
            Property::Composer => Role::Composer,
            Property::Lyricist => Role::Lyricist,
            Property::Writer => Role::Writer,
            Property::Producer => Role::Producer,
            Property::Arranger => Role::Arranger,
            Property::Conductor => Role::Conductor,
            Property::Performer => Role::Performer,
            Property::Engineer => Role::Engineer,
            Property::Mixer => Role::Mixer,
            Property::Remixer => Role::Remixer,
            Property::DjMixer => Role::DjMixer,
            Property::Title
            | Property::Artist
            | Property::Featured
            | Property::AlbumArtist
            | Property::Album
            | Property::Genre
            | Property::Year
            | Property::ReleaseType
            | Property::ReleaseCountry
            | Property::ReleaseDate
            | Property::OriginalReleaseDate
            | Property::ReleaseStatus
            | Property::Label
            | Property::Track
            | Property::Disc
            | Property::Duration
            | Property::Format
            | Property::Folder
            | Property::Added
            | Property::Tracks
            | Property::Plays
            | Property::Custom(_)
            | Property::LastPlayed => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Property::Custom(_) => "Property", // The display name lives in the profile.
            Property::Title => "Title",
            Property::Artist => "Artist",
            Property::Featured => "Featured artist",
            Property::AlbumArtist => "Album artist",
            Property::Album => "Album",
            Property::Genre => "Genre",
            Property::Year => "Year",
            Property::ReleaseType => "Release type",
            Property::ReleaseCountry => "Release country",
            Property::ReleaseDate => "Release date",
            Property::OriginalReleaseDate => "Original release date",
            Property::ReleaseStatus => "Release status",
            Property::Label => "Label",
            Property::Track => "Track number",
            Property::Disc => "Disc number",
            Property::Duration => "Duration",
            Property::Format => "Format",
            Property::Folder => "Folder",
            Property::Added => "Date added",
            Property::Tracks => "Track count",
            Property::Plays => "Plays",
            Property::LastPlayed => "Last played",
            Property::Writer => "Writer",
            Property::Arranger => "Arranger",
            Property::Conductor => "Conductor",
            Property::Performer => "Performer",
            Property::Engineer => "Engineer",
            Property::Mixer => "Mixer",
            Property::Remixer => "Remixer",
            Property::DjMixer => "DJ mixer",
            Property::Composer => "Composer",
            Property::Lyricist => "Lyricist",
            Property::Producer => "Producer",
        }
    }

    pub fn from_label(label: &str) -> Option<Property> {
        Property::ALL.into_iter().chain([Property::Tracks]).find(|p| p.label() == label)
    }

    pub fn kind(self) -> Kind {
        match self {
            Property::Custom(field) => field.kind,
            Property::Title | Property::Album | Property::ReleaseCountry | Property::ReleaseStatus | Property::Label | Property::Format | Property::Folder => Kind::Text,
            Property::Artist | Property::Featured | Property::AlbumArtist | Property::Genre | Property::ReleaseType => Kind::List,
            Property::Composer
            | Property::Lyricist
            | Property::Writer
            | Property::Producer
            | Property::Arranger
            | Property::Conductor
            | Property::Performer
            | Property::Engineer
            | Property::Mixer
            | Property::Remixer
            | Property::DjMixer => Kind::List,
            Property::Year | Property::Track | Property::Disc | Property::Tracks | Property::Plays => Kind::Number,
            Property::Duration => Kind::Duration,
            Property::Added | Property::LastPlayed | Property::ReleaseDate | Property::OriginalReleaseDate => Kind::Date,
        }
    }

    pub fn value(self, r: &impl Record) -> Value {
        r.value(self)
    }

    /// A song's value.
    pub(crate) fn track_value(self, t: &Track) -> Value {
        match self {
            Property::Custom(field) => t.album_properties.value(field),
            Property::Title => Value::Text(t.title.clone()),
            Property::Artist => list(&t.artists),
            Property::Featured => list(&t.featured),
            Property::AlbumArtist => list(&t.album_artists),
            Property::Album => text(t.album.as_deref()),
            Property::Genre => list(&t.genres),
            Property::Year => number(t.year.map(f64::from)),
            Property::ReleaseType => list(t.release_types.names()),
            Property::ReleaseCountry => text(t.release_country.as_deref()),
            Property::ReleaseDate => date(t.release_date),
            Property::OriginalReleaseDate => date(t.original_release_date),
            Property::ReleaseStatus => text(t.release_status.as_deref()),
            Property::Label => text(t.label.as_deref()),
            Property::Track => number(t.number.map(f64::from)),
            Property::Disc => number(t.disc.map(f64::from)),
            Property::Duration => number(t.duration),
            Property::Format => text(t.path.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref()),
            Property::Folder => text(t.path.parent().and_then(|p| p.to_str())),
            Property::Added => number(t.added.map(|s| s as f64)),
            Property::Tracks => Value::None,
            Property::Plays => Value::Number(f64::from(t.plays)),
            Property::LastPlayed => number(t.last_played.map(|s| s as f64)),
            Property::Composer
            | Property::Lyricist
            | Property::Writer
            | Property::Producer
            | Property::Arranger
            | Property::Conductor
            | Property::Performer
            | Property::Engineer
            | Property::Mixer
            | Property::Remixer
            | Property::DjMixer => self.role().map_or(Value::None, |role| list(&t.credited(role))),
        }
    }

    /// The values a record groups under: one per list item, `None` alone when it has none.
    pub fn group_keys(self, r: &impl Record) -> Vec<Value> {
        match r.value(self) {
            Value::List(items) => items.into_iter().map(Value::Text).collect(),
            Value::Number(n) if self.kind() == Kind::Date => vec![Value::Number(day_start(n))],
            // Exact durations would make a group per song; group by the minute instead.
            Value::Number(n) if self.kind() == Kind::Duration => vec![Value::Number((n / 60.0).floor() * 60.0)],
            v => vec![v],
        }
    }

    /// How a group reads in its header: a minute of durations reads as a range.
    pub fn group_title(self, v: &Value) -> String {
        match v {
            Value::Number(n) if self.kind() == Kind::Duration => {
                let m = (*n / 60.0) as u64;
                format!("{m}:00 – {m}:59")
            }
            v => self.display(v),
        }
    }

    /// How a value reads in a group header or filter summary.
    pub fn display(self, v: &Value) -> String {
        match v {
            Value::None => format!("No {}", self.label().to_lowercase()),
            // A note's lines run together where there's only room for one.
            Value::Text(s) if self.kind() == Kind::Notes => one_line(s),
            Value::Text(s) => s.clone(),
            Value::List(items) => items.join(", "),
            Value::Date(d) => d.to_string(),
            Value::Number(n) => match self.kind() {
                Kind::Duration => crate::view::clock(*n),
                Kind::Date => format_date(*n as i64),
                Kind::Time => format_time(*n as i64),
                Kind::DateTime => format!("{} {}", format_date(*n as i64), format_time(*n as i64)),
                Kind::Number if matches!(self, Property::Custom(_)) => n.to_string(),
                _ => format_number(*n),
            },
        }
    }
}

pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn text(s: Option<&str>) -> Value {
    s.filter(|s| !s.is_empty()).map_or(Value::None, |s| Value::Text(s.to_string()))
}

pub(crate) fn list(v: &[String]) -> Value {
    if v.is_empty() { Value::None } else { Value::List(v.to_vec()) }
}

pub(crate) fn number(n: Option<f64>) -> Value {
    n.map_or(Value::None, Value::Number)
}

pub(crate) fn date(d: Option<PartialDate>) -> Value {
    d.map_or(Value::None, Value::Date)
}

impl Record for Track {
    fn value(&self, p: Property) -> Value {
        p.track_value(self)
    }

    fn matches(&self, query: &str) -> bool {
        Track::matches(self, query)
    }
}

impl Value {
    pub fn is_none(&self) -> bool {
        matches!(self, Value::None)
    }

    /// Ascending order: numbers by size, text ignoring case, and no value last either way
    /// (the caller keeps it last when reversing).
    pub fn compare(&self, other: &Value) -> Ordering {
        match (self, other) {
            (Value::None, Value::None) => Ordering::Equal,
            (Value::None, _) => Ordering::Greater,
            (_, Value::None) => Ordering::Less,
            (Value::Number(a), Value::Number(b)) => a.total_cmp(b),
            (Value::Date(a), Value::Date(b)) => a.cmp(b),
            (a, b) => natural(&a.sort_text(), &b.sort_text()),
        }
    }

    fn sort_text(&self) -> String {
        match self {
            Value::None => String::new(),
            Value::Text(s) => s.to_lowercase(),
            Value::List(items) => items.join(", ").to_lowercase(),
            Value::Number(n) => format_number(*n),
            Value::Date(d) => d.to_string(),
        }
    }
}

/// Text order with runs of digits compared as numbers, so "Disc 2" sorts before "Disc 10".
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits
                };
                let (da, db) = (take(&mut a), take(&mut b));
                let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

pub fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { format!("{n:.2}") }
}

/// A date as precise as its tag: "2025-09-26", "2024-04" or "2020". A less precise one sorts
/// before the dates it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PartialDate {
    year: u32,
    month: Option<u32>,
    day: Option<u32>,
}

impl PartialDate {
    /// Reads "2025-09-26", with `/` or `.` between the parts too, and drops a time after it. A
    /// month or day that can't be one is left out.
    pub fn parse(s: &str) -> Option<PartialDate> {
        let mut parts = s.trim().splitn(3, ['-', '/', '.']);
        let year = parts.next()?.parse().ok().filter(|y| (1000..=9999).contains(y))?;
        let month = parts.next().and_then(|m| m.parse().ok()).filter(|m| (1..=12).contains(m));
        let day = month.and_then(|m| {
            let digits: String = parts.next()?.chars().take_while(char::is_ascii_digit).collect();
            let d = digits.parse().ok()?;
            (civil_from_days(days_from_civil(i64::from(year), m, d)) == (i64::from(year), m, d)).then_some(d)
        });
        Some(PartialDate { year, month, day })
    }

    /// The most precise of several tags' dates, the first of those that tie.
    pub fn best<'a>(tags: impl Iterator<Item = &'a str>) -> Option<PartialDate> {
        tags.filter_map(PartialDate::parse).reduce(|best, d| if d.precision() > best.precision() { d } else { best })
    }

    fn precision(self) -> u8 {
        u8::from(self.month.is_some()) + u8::from(self.day.is_some())
    }

    /// Seconds since the Unix epoch at the start of its first day, which is what filters compare.
    pub fn start(self) -> i64 {
        days_from_civil(i64::from(self.year), self.month.unwrap_or(1), self.day.unwrap_or(1)) * 86_400
    }
}

impl std::fmt::Display for PartialDate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04}", self.year)?;
        for part in [self.month, self.day].into_iter().flatten() {
            write!(f, "-{part:02}")?;
        }
        Ok(())
    }
}

const DAY: f64 = 86_400.0;

fn day_start(secs: f64) -> f64 {
    (secs / DAY).floor() * DAY
}

/// `YYYY-MM-DD` (UTC) for seconds since the Unix epoch.
pub fn format_date(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Seconds since the Unix epoch at the start of a `YYYY-MM-DD` (UTC) date.
pub fn parse_date(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() != 10 || !s.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }) {
        return None;
    }
    let mut parts = s.splitn(3, '-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let days = days_from_civil(y, m, d);
    (y > 0 && civil_from_days(days) == (y, m, d)).then_some(days * 86_400)
}

fn parse_time(s: &str) -> Option<i64> {
    let (h, m) = s.split_once(':')?;
    if h.len() != 2 || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) { return None; }
    let (h, m) = (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?);
    (h < 24 && m < 60).then_some(h * 3600 + m * 60)
}

fn format_time(secs: i64) -> String {
    let mins = secs.rem_euclid(86400) / 60;
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

/// Howard Hinnant's days-from-civil.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip_through_days() {
        assert_eq!(format_date(0), "1970-01-01");
        assert_eq!(format_date(1_700_000_000), "2023-11-14");
        assert_eq!(parse_date("2023-11-14"), Some(1_699_920_000));
        assert_eq!(parse_date("2024-02-29").map(format_date).as_deref(), Some("2024-02-29"));
        assert_eq!(parse_date("2024-13-01"), None);
        assert_eq!(parse_date("soon"), None);
    }

    #[test]
    fn tag_dates_keep_their_precision() {
        let shown = |s: &str| PartialDate::parse(s).map(|d| d.to_string());
        assert_eq!(shown("2025-09-26").as_deref(), Some("2025-09-26"));
        assert_eq!(shown("2025/9/6").as_deref(), Some("2025-09-06"));
        assert_eq!(shown("2025-09-26T00:00:00Z").as_deref(), Some("2025-09-26"));
        assert_eq!(shown("2024-04").as_deref(), Some("2024-04"));
        assert_eq!(shown(" 2020 ").as_deref(), Some("2020"));
        assert_eq!(shown("2020-00-00").as_deref(), Some("2020"));
        assert_eq!(shown("2023-02-30").as_deref(), Some("2023-02"), "a day the month doesn't have");
        assert_eq!(shown("0000"), None);
        assert_eq!(shown("soon"), None);
        let best = |tags: &[&str]| PartialDate::best(tags.iter().copied()).map(|d| d.to_string());
        assert_eq!(best(&["2024", "2024-10-25", "2024-10"]).as_deref(), Some("2024-10-25"));
        assert_eq!(best(&["2020", "2021"]).as_deref(), Some("2020"));
        let d = |s: &str| PartialDate::parse(s).unwrap();
        assert!(d("2020") < d("2020-01") && d("2020-01") < d("2020-01-01") && d("2020-12-31") < d("2021"));
        assert_eq!(d("2023-11-14").start(), parse_date("2023-11-14").unwrap());
        assert_eq!(d("2024").start(), parse_date("2024-01-01").unwrap());
    }

    #[test]
    fn text_compares_naturally_and_ignores_case() {
        let t = |s: &str| Value::Text(s.into());
        assert_eq!(t("Disc 2").compare(&t("disc 10")), Ordering::Less);
        assert_eq!(t("abba").compare(&t("ABBA")), Ordering::Equal);
        assert_eq!(t("b").compare(&Value::None), Ordering::Less, "no value sorts last");
    }

    #[test]
    fn every_property_has_a_unique_label() {
        for p in Property::ALL.into_iter().chain([Property::Tracks]) {
            assert_eq!(Property::from_label(p.label()), Some(p));
        }
    }
}
