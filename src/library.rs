//! Finding audio files under folders, reading their tags, and reading cover art.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, TaggedFile, TaggedFileExt};
use lofty::id3::v2::Id3v2Tag;
use lofty::mp4::{AtomData, AtomIdent, Ilst};
use lofty::ogg::tag::VorbisComments;
use lofty::picture::PictureType;
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag, TagType};

use crate::album::capitalized;
use crate::credits::{self, Credit, Role};
use crate::query::property::PartialDate;

/// Extensions rodio (through symphonia) can decode.
pub const AUDIO_EXTENSIONS: &[&str] = &["mp3", "flac", "ogg", "oga", "wav", "m4a", "mp4", "aac", "aif", "aiff", "caf"];

/// File names checked next to a track when it embeds no cover.
const FOLDER_COVERS: &[&str] = &["cover.jpg", "cover.jpeg", "cover.png", "folder.jpg", "folder.png", "front.jpg", "front.png"];

/// Artist names and MusicBrainz artist IDs as the tags list them, one per act. Each ID list
/// lines up with its names when the counts match.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaggedArtists {
    /// `ARTISTS`, else the artist tag when it holds several values.
    pub artists: Vec<String>,
    pub artist_ids: Vec<String>,
    /// `ALBUMARTISTS`.
    pub album_artists: Vec<String>,
    pub album_artist_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    /// Read-only for queries, linked after album grouping.
    pub album_properties: std::sync::Arc<crate::properties::Values>,
    pub path: PathBuf,
    pub title: String,
    /// Every artist of the song, main then featured, one per act. [`crate::credits::resolve`]
    /// fills it from `credit`, `tagged` and the title.
    pub artists: Vec<String>,
    /// The artists the song features ("feat. C"), also in `artists`.
    pub featured: Vec<String>,
    /// The artist tag as written, as in "A & B feat. C". `None` when the file names several
    /// artist values and no one line.
    pub credit: Option<String>,
    /// The album artist tag as written, as in "A & B".
    pub album_artist: Option<String>,
    /// The album's artists one per act, filled with `artists`.
    pub album_artists: Vec<String>,
    /// The per-act names and MusicBrainz IDs the tags hold, as read.
    pub tagged: TaggedArtists,
    pub album: Option<String>,
    /// Genres; split on `;` and `,`, and across separate tag items.
    pub genres: Vec<String>,
    /// From the recording date, else the year, release date or original release date.
    pub year: Option<u32>,
    /// The album's release types, as this song's tags give them.
    pub release_types: crate::album::ReleaseTypes,
    /// The country's name, or "Worldwide" or "Europe".
    pub release_country: Option<String>,
    /// When this edition came out, as precisely as the tags say.
    pub release_date: Option<PartialDate>,
    /// When the release first came out.
    pub original_release_date: Option<PartialDate>,
    /// "Official", "Bootleg", "Promotion"…
    pub release_status: Option<String>,
    /// Composers, lyricists, producers and the other people the tags credit.
    pub credits: Vec<Credit>,
    pub label: Option<String>,
    pub disc: Option<u32>,
    pub number: Option<u32>,
    /// Seconds, when the file's properties could be read.
    pub duration: Option<f64>,
    /// When the file was created (else last modified), in seconds since the Unix epoch.
    pub added: Option<i64>,
    /// The MusicBrainz recording ID (`MUSICBRAINZ_TRACKID`), sent with scrobbles.
    pub recording_id: Option<String>,
    /// How many times the song has played, from [`crate::plays`]; copies share their plays.
    pub plays: u32,
    /// When it last played, in seconds since the Unix epoch.
    pub last_played: Option<i64>,
}

impl Track {
    /// The artists as one line, for display: the artist tag as written, else the artists.
    pub fn artist(&self) -> Option<String> {
        self.credit.clone().or_else(|| (!self.artists.is_empty()).then(|| self.artists.join(", ")))
    }

    /// The artists that aren't featured, as one line.
    pub fn main_artist(&self) -> Option<String> {
        let main: Vec<&str> = self.artists.iter().filter(|a| !self.featured.contains(a)).map(String::as_str).collect();
        (!main.is_empty()).then(|| main.join(", "))
    }

    /// The names credited with `role`.
    pub fn credited(&self, role: Role) -> Vec<String> {
        credits::names(&self.credits, role)
    }

    /// Whether every word of `query` (already lowercased) appears in the title, artist or album.
    pub fn matches(&self, query: &str) -> bool {
        if query.split_whitespace().next().is_none() {
            return true;
        }
        let haystack = format!(
            "{} {} {}",
            self.title.to_lowercase(),
            format!("{} {}", self.artist().unwrap_or_default(), self.artists.join(" ")).to_lowercase(),
            self.album.as_deref().map(str::to_lowercase).unwrap_or_default()
        );
        query.split_whitespace().all(|word| haystack.contains(word))
    }

    /// Library order: artist, album, disc, track number, then title, ignoring case.
    fn sort_key(&self) -> (String, String, u32, u32, String) {
        (
            self.main_artist().unwrap_or_default().to_lowercase(),
            self.album.as_deref().map(str::to_lowercase).unwrap_or_default(),
            self.disc.unwrap_or(0),
            self.number.unwrap_or(0),
            self.title.to_lowercase(),
        )
    }
}

/// Sorts into library order.
pub fn sort(tracks: &mut [Track]) {
    tracks.sort_by_cached_key(Track::sort_key);
}

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

pub enum ScanMsg {
    /// Files found so far.
    Progress(usize),
    /// The sorted library and the files or folders that couldn't be read.
    Done { tracks: Vec<Track>, errors: Vec<String> },
}

/// Most threads reading tags at once. They mostly wait for the disk, which serves several reads
/// at a time: 16 read a library that isn't in memory about five times as fast as one.
const MAX_READERS: usize = 16;

/// Scans `roots` (folders, searched recursively, or audio files) on a worker thread, which reads
/// the files' tags on several more. It calls `wake` after each message and stops early once the
/// receiver is dropped.
pub fn scan(roots: Vec<PathBuf>, wake: impl Fn() + Send + 'static) -> Receiver<ScanMsg> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("library-scan".into())
        .spawn(move || {
            let mut files = Vec::new();
            let mut errors = Vec::new();
            for root in &roots {
                collect(root, &mut files, &mut errors);
            }
            let progress = |read: usize| !read.is_multiple_of(50) || send(&tx, ScanMsg::Progress(read), &wake);
            let Some(mut tracks) = read_tracks(&files, progress) else { return };
            sort(&mut tracks);
            send(&tx, ScanMsg::Done { tracks, errors }, &wake);
        })
        .expect("spawn the library scan thread");
    rx
}

/// Reads `files` on several threads, keeping their order. `progress` hears how many are read
/// after each one; once it returns false the reading stops and there's no result.
fn read_tracks(files: &[PathBuf], mut progress: impl FnMut(usize) -> bool) -> Option<Vec<Track>> {
    let readers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(MAX_READERS).min(files.len());
    let next = AtomicUsize::new(0);
    let (tx, rx) = channel();
    let mut tracks: Vec<Option<Track>> = vec![None; files.len()];
    std::thread::scope(|scope| {
        for _ in 0..readers {
            let (tx, next) = (tx.clone(), &next);
            scope.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(i) else { return };
                    // The receiver goes away when the scan is no longer wanted.
                    if tx.send((i, read_track(path.clone()))).is_err() {
                        return;
                    }
                }
            });
        }
        drop(tx);
        for (n, (i, track)) in rx.into_iter().enumerate() {
            tracks[i] = Some(track);
            if !progress(n + 1) {
                return false;
            }
        }
        true
    })
    .then(|| tracks.into_iter().flatten().collect())
}

fn send(tx: &Sender<ScanMsg>, msg: ScanMsg, wake: &impl Fn()) -> bool {
    let sent = tx.send(msg).is_ok();
    if sent {
        wake();
    }
    sent
}

fn collect(path: &Path, files: &mut Vec<PathBuf>, errors: &mut Vec<String>) {
    if path.is_file() {
        if is_audio(path) {
            files.push(path.to_path_buf());
        }
        return;
    }
    let entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(e) => return errors.push(format!("{}: {e}", path.display())),
    };
    let mut children: Vec<_> = entries.filter_map(Result::ok).collect();
    children.sort_by_key(|e| e.file_name());
    for entry in children {
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        // `file_type` doesn't follow symlinks, so a link back up the tree can't loop the scan.
        let Ok(kind) = entry.file_type() else { continue };
        if hidden {
            continue;
        }
        if kind.is_dir() {
            collect(&entry.path(), files, errors);
        } else if is_audio(&entry.path()) {
            files.push(entry.path());
        }
    }
}

fn read_track(path: PathBuf) -> Track {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    let tagged = Probe::open(&path).and_then(|p| p.options(ParseOptions::new().read_cover_art(false)).read());
    let added = file_added(&path);
    let Ok(tagged) = tagged else {
        return Track { path, title: stem, added, ..Track::default() };
    };
    let tag = best_tag(&tagged);
    let text = |f: fn(&Tag) -> Option<std::borrow::Cow<'_, str>>| {
        tag.and_then(f).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    };
    let item = |key: ItemKey| tag.and_then(|t| t.get_string(key)).map(str::trim).filter(|v| !v.is_empty()).map(String::from);
    let strings = |key: ItemKey| tag.into_iter().flat_map(move |t| t.get_strings(key));
    let many = |keys: &[ItemKey], separators: &[char]| -> Vec<String> {
        let values = tag.into_iter().flat_map(|t| keys.iter().flat_map(move |&k| t.get_strings(k)));
        split_values(values, separators)
    };
    let duration = tagged.properties().duration().as_secs_f64();
    // One artist line ("A & B feat. C") is the credit; several values are a list of acts.
    let artist_values = many(&[ItemKey::TrackArtist], &[';', '\0']);
    let (credit, listed) = match artist_values.as_slice() {
        [one] => (Some(one.clone()), Vec::new()),
        _ => (None, artist_values),
    };
    let per_act = many(&[ItemKey::TrackArtists], &[';', '\0']);
    let ids = |key: ItemKey| many(&[key], &[';', '/', '\0']);
    let credits = Role::ALL
        .into_iter()
        .flat_map(|role| many(&[role.key()], &[';', '\0']).into_iter().map(move |v| Credit::parse(role, &v)))
        .collect();
    Track {
        title: text(|t| t.title()).unwrap_or(stem),
        credit,
        album_artist: item(ItemKey::AlbumArtist),
        tagged: TaggedArtists {
            artists: if per_act.is_empty() { listed } else { per_act },
            artist_ids: ids(ItemKey::MusicBrainzArtistId),
            album_artists: many(&[ItemKey::AlbumArtists], &[';', '\0']),
            album_artist_ids: ids(ItemKey::MusicBrainzReleaseArtistId),
        },
        album: text(|t| t.album()),
        genres: many(&[ItemKey::Genre], &[';', ',', '\0']),
        year: tag.and_then(year),
        release_types: crate::album::ReleaseTypes::parse(strings(ItemKey::MusicBrainzReleaseType), item(ItemKey::FlagCompilation).as_deref()),
        release_country: item(ItemKey::ReleaseCountry).map(|c| crate::countries::name(&c)),
        release_date: [ItemKey::RecordingDate, ItemKey::ReleaseDate, ItemKey::Year].into_iter().find_map(|k| PartialDate::best(strings(k))),
        // `ORIGINALYEAR` reads as the same key as `ORIGINALDATE`, so the more precise one is taken.
        original_release_date: PartialDate::best(strings(ItemKey::OriginalReleaseDate)),
        release_status: tag.and_then(release_status),
        credits,
        label: item(ItemKey::Label).or_else(|| item(ItemKey::Publisher)),
        disc: tag.and_then(|t| t.disk()),
        number: tag.and_then(|t| t.track()),
        duration: (duration > 0.0).then_some(duration),
        added,
        recording_id: item(ItemKey::MusicBrainzRecordingId),
        path,
        plays: 0,
        last_played: None,
        album_properties: Default::default(),
        ..Track::default()
    }
}

/// The release status Picard writes. Lofty has no key for it, so this reads the format's own tag.
fn release_status(tag: &Tag) -> Option<String> {
    const NAME: &str = "MusicBrainz Album Status";
    let first = |values: &[Option<&str>]| values.iter().flatten().map(|v| v.trim()).find(|v| !v.is_empty()).map(|v| capitalized(&v.to_lowercase()));
    match tag.tag_type() {
        TagType::VorbisComments => {
            let v = VorbisComments::from(tag.clone());
            first(&[v.get("RELEASESTATUS"), v.get("MUSICBRAINZ_ALBUMSTATUS")])
        }
        TagType::Id3v2 => first(&[Id3v2Tag::from(tag.clone()).get_user_text(NAME)]),
        TagType::Mp4Ilst => {
            let ilst = Ilst::from(tag.clone());
            let atom = ilst.get(&AtomIdent::Freeform { mean: "com.apple.iTunes".into(), name: NAME.into() })?;
            let text = atom.data().find_map(|d| match d {
                AtomData::UTF8(s) | AtomData::UTF16(s) => Some(s.as_str()),
                _ => None,
            });
            first(&[text])
        }
        _ => None,
    }
}

/// Splits tag values on `separators`, trimming, dropping empties and repeats (ignoring case).
pub fn split_values<'a>(values: impl Iterator<Item = &'a str>, separators: &[char]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in values.flat_map(|v| v.split(separators)) {
        let part = part.trim();
        if !part.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(part)) {
            out.push(part.to_string());
        }
    }
    out
}

fn year(tag: &Tag) -> Option<u32> {
    let parsed = |key: ItemKey| {
        let text = tag.get_string(key)?;
        // Dates start with the year: "2016", "2016-05-20", "2016/05".
        let digits: String = text.trim().chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u32>().ok().filter(|y| (1000..=9999).contains(y))
    };
    tag.date()
        .map(|d| u32::from(d.year))
        .or_else(|| [ItemKey::Year, ItemKey::ReleaseDate, ItemKey::OriginalReleaseDate].into_iter().find_map(parsed))
}

fn file_added(path: &Path) -> Option<i64> {
    let meta = std::fs::metadata(path).ok()?;
    let time = meta.created().or_else(|_| meta.modified()).ok()?;
    let secs = time.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    i64::try_from(secs).ok()
}

fn best_tag(tagged: &TaggedFile) -> Option<&Tag> {
    tagged.primary_tag().or_else(|| tagged.first_tag())
}

/// The track's cover: its embedded front cover (else its first picture), else an image file
/// beside it. None when it has neither.
pub fn read_cover(path: &Path) -> Option<Vec<u8>> {
    let embedded = Probe::open(path).and_then(|p| p.read()).ok().and_then(|tagged| {
        let pictures: Vec<_> = tagged.tags().iter().flat_map(|t| t.pictures()).collect();
        let front = pictures.iter().find(|p| p.pic_type() == PictureType::CoverFront).or(pictures.first());
        front.map(|p| p.data().to_vec())
    });
    embedded.or_else(|| {
        let dir = path.parent()?;
        FOLDER_COVERS.iter().find_map(|name| std::fs::read(dir.join(name)).ok())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: Option<&str>, album: Option<&str>, number: Option<u32>) -> Track {
        Track {
            path: PathBuf::from(format!("/music/{title}.mp3")),
            title: title.into(),
            artists: artist.into_iter().map(Into::into).collect(),
            credit: artist.map(Into::into),
            album: album.map(Into::into),
            number,
            duration: Some(1.0),
            ..Track::default()
        }
    }

    #[test]
    fn multi_value_tags_split_trim_and_drop_repeats() {
        let genres = split_values(["Rock;Indie Rock", " rock , Dream Pop", ""].into_iter(), &[';', ',']);
        assert_eq!(genres, ["Rock", "Indie Rock", "Dream Pop"]);
        let artists = split_values(["Armand Hammer & The Alchemist", "Big Thief;Laraaji"].into_iter(), &[';']);
        assert_eq!(artists, ["Armand Hammer & The Alchemist", "Big Thief", "Laraaji"], "only `;` separates artists");
    }

    #[test]
    fn release_status_reads_from_each_format() {
        let mut vorbis = VorbisComments::default();
        vorbis.push("RELEASESTATUS".into(), "pseudo-release".into());
        assert_eq!(release_status(&Tag::from(vorbis)).as_deref(), Some("Pseudo-release"));
        let mut vorbis = VorbisComments::default();
        vorbis.push("RELEASESTATUS".into(), "".into());
        vorbis.push("MUSICBRAINZ_ALBUMSTATUS".into(), "Official".into());
        assert_eq!(release_status(&Tag::from(vorbis)).as_deref(), Some("Official"), "an empty tag is passed over");

        let mut id3 = Id3v2Tag::default();
        id3.insert_user_text("MusicBrainz Album Status".into(), "bootleg".into());
        assert_eq!(release_status(&Tag::from(id3)).as_deref(), Some("Bootleg"));

        let mut ilst = Ilst::default();
        let ident = AtomIdent::Freeform { mean: "com.apple.iTunes".into(), name: "MusicBrainz Album Status".into() };
        ilst.insert(lofty::mp4::Atom::new(ident, AtomData::UTF8("official".into())));
        assert_eq!(release_status(&Tag::from(ilst)).as_deref(), Some("Official"));

        assert_eq!(release_status(&Tag::from(VorbisComments::default())), None);
    }

    #[test]
    fn search_matches_every_word_across_fields_ignoring_case() {
        let t = track("Sun Gong", Some("Laraaji"), Some("Celestial Vibration"), None);
        assert!(t.matches("laraaji sun"));
        assert!(t.matches("celestial"));
        assert!(!t.matches("laraaji moon"));
        assert!(t.matches(""));
    }

    #[test]
    fn audio_extensions_ignore_case() {
        assert!(is_audio(Path::new("a/B.FLAC")));
        assert!(is_audio(Path::new("x.m4a")));
        assert!(!is_audio(Path::new("cover.jpg")));
        assert!(!is_audio(Path::new("noext")));
    }

    #[test]
    fn library_sorts_by_artist_album_then_track_number() {
        let mut v = [
            track("B", Some("zed"), Some("one"), Some(1)),
            track("Second", Some("Abe"), Some("one"), Some(2)),
            track("First", Some("abe"), Some("one"), Some(1)),
        ];
        v.sort_by_cached_key(Track::sort_key);
        let titles: Vec<_> = v.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["First", "Second", "B"]);
    }

    #[test]
    fn scanning_finds_audio_recursively_skipping_hidden_and_other_files() {
        let root = std::env::temp_dir().join(format!("peri-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("album")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        for f in ["album/01 Intro.mp3", "album/cover.jpg", ".hidden/x.mp3", "loose.flac"] {
            std::fs::write(root.join(f), b"not really audio").unwrap();
        }
        let rx = scan(vec![root.clone()], || {});
        let tracks = loop {
            match rx.recv().unwrap() {
                ScanMsg::Progress(_) => {}
                ScanMsg::Done { tracks, .. } => break tracks,
            }
        };
        let mut titles: Vec<_> = tracks.iter().map(|t| t.title.as_str()).collect();
        titles.sort();
        assert_eq!(titles, ["01 Intro", "loose"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tags_read_in_parallel_keep_the_files_order_and_count_every_file() {
        let files: Vec<PathBuf> = (0..300).map(|n| PathBuf::from(format!("/nonexistent/{n}.flac"))).collect();
        let mut counts = Vec::new();
        let tracks = read_tracks(&files, |n| {
            counts.push(n);
            true
        });
        let paths: Vec<PathBuf> = tracks.expect("the reading finished").into_iter().map(|t| t.path).collect();
        assert_eq!(paths, files);
        assert_eq!(counts, (1..=300).collect::<Vec<_>>());
        assert_eq!(read_tracks(&[], |_| true), Some(Vec::new()));
    }

    #[test]
    fn reading_tags_stops_when_progress_says_so() {
        let files: Vec<PathBuf> = (0..300).map(|n| PathBuf::from(format!("/nonexistent/{n}.flac"))).collect();
        let mut heard = 0;
        let tracks = read_tracks(&files, |n| {
            heard = n;
            n < 10
        });
        assert_eq!((tracks, heard), (None, 10));
    }
}
