//! Album covers for the grid and lists: read from a song, decoded and shrunk on worker threads,
//! and cached by count so a library of thousands of albums holds only the covers in view.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use rune::{Image, ImageCache, ImageId, Waker};

/// Cover edge in pixels for cards and lists: twice the largest card at 2× is ~440 px.
pub const THUMB_PX: u32 = 480;
/// Covers kept decoded. At 480 px a cover is 0.9 MB (plus mips), so this caps them near 200 MB.
const CAPACITY: usize = 160;
const WORKERS: usize = 3;

#[derive(Clone)]
pub(crate) enum Slot {
    /// Being read and shrunk.
    Pending,
    /// The song has no cover.
    Missing,
    Ready(Image),
}

struct Job {
    path: PathBuf,
}

/// A worker's answer: the song, and its shrunk cover if it has one.
type Done = (PathBuf, Option<Image>);

/// Covers keyed by the song they're read from (an album's first song). Views ask for covers
/// as they build cards, so the cache is behind a `RefCell`.
pub struct Covers {
    inner: RefCell<Inner<PathBuf>>,
    jobs: Option<Sender<Job>>,
    done: Option<Receiver<Done>>,
    /// Shared with the workers: it hashes every pixel of an image it's given, over a millisecond a
    /// cover, which would drop frames when a batch arrives while scrolling.
    images: Arc<ImageCache>,
}

/// Decoded images by key, evicted least recently used first. Artist pictures share it.
pub(crate) struct Inner<K> {
    /// Each slot with the generation it was last touched in.
    pub(crate) slots: HashMap<K, (Slot, u64)>,
    /// Most slots kept once they're no longer in view.
    capacity: usize,
    /// Bumped when covers arrive, so memoized cards rebuild with them.
    generation: u64,
}

impl Covers {
    pub fn new(waker: Waker) -> Covers {
        let (jobs, rx) = channel::<Job>();
        let (done_tx, done) = channel();
        let rx = Arc::new(Mutex::new(rx));
        let images = Arc::new(ImageCache::new(waker.clone()));
        for n in 0..WORKERS {
            let (rx, done_tx, waker, images) = (rx.clone(), done_tx.clone(), waker.clone(), images.clone());
            std::thread::Builder::new()
                .name(format!("covers-{n}"))
                .spawn(move || loop {
                    let Ok(job) = rx.lock().unwrap_or_else(|e| e.into_inner()).recv() else { return };
                    let thumb = crate::library::read_cover(&job.path).and_then(|bytes| shrink(&bytes, THUMB_PX));
                    let image = thumb.map(|(w, h, rgba)| images.rgba(w, h, rgba));
                    if done_tx.send((job.path, image)).is_err() {
                        return;
                    }
                    waker();
                })
                .expect("spawn a cover worker");
        }
        Covers { inner: RefCell::new(Inner::new(CAPACITY)), jobs: Some(jobs), done: Some(done), images }
    }

    /// Reads and shrinks covers on the calling thread, for headless runs and tests, whose
    /// frames run on a virtual clock and must show what a settled window shows.
    pub fn synchronous(waker: Waker) -> Covers {
        Covers { inner: RefCell::new(Inner::new(CAPACITY)), jobs: None, done: None, images: Arc::new(ImageCache::new(waker)) }
    }

    /// The cover for `song`, asking for it when it isn't known yet. `None` while it loads or
    /// when there is none; the view draws a placeholder either way.
    pub fn get(&self, song: &PathBuf) -> Option<Image> {
        let known = self.inner.borrow().slots.get(song).cloned();
        match known {
            Some((Slot::Ready(image), _)) => {
                self.inner.borrow_mut().touch(song);
                Some(image)
            }
            // In use like any other: evicted while in view, it would be asked for again, and each
            // answer rebuilds the cards, which ask again, without end.
            Some((Slot::Missing, _)) => {
                self.inner.borrow_mut().touch(song);
                None
            }
            Some((Slot::Pending, _)) => None,
            None => match &self.jobs {
                Some(jobs) => {
                    self.inner.borrow_mut().slots.insert(song.clone(), (Slot::Pending, 0));
                    let _ = jobs.send(Job { path: song.clone() });
                    None
                }
                None => {
                    let thumb = crate::library::read_cover(song).and_then(|bytes| shrink(&bytes, THUMB_PX));
                    let image = thumb.map(|(w, h, rgba)| self.images.rgba(w, h, rgba));
                    if let Some(image) = &image {
                        // The cache decodes on its own worker; a snapshot waits for it.
                        let _ = image.wait();
                    }
                    self.inner.borrow_mut().arrive(song.clone(), image.clone().map_or(Slot::Missing, Slot::Ready));
                    image
                }
            },
        }
    }

    /// The cover `get` gives for `song`, without asking for it. Cards kept while it stays the same
    /// check it whenever the view is built, which counts as a use: their covers are in view.
    pub fn shown(&self, song: &PathBuf) -> Option<ImageId> {
        let mut inner = self.inner.borrow_mut();
        inner.touch(song);
        match &inner.slots.get(song)?.0 {
            Slot::Ready(image) => Some(image.id()),
            Slot::Pending | Slot::Missing => None,
        }
    }

    /// Takes finished covers; true when any arrived.
    pub fn drain(&self) -> bool {
        let Some(done) = &self.done else { return false };
        let arrived: Vec<(PathBuf, Slot)> = done.try_iter().map(|(path, image)| (path, image.map_or(Slot::Missing, Slot::Ready))).collect();
        let any = !arrived.is_empty();
        if any {
            // One generation for the batch, so covers in view stay protected for all of it.
            self.inner.borrow_mut().arrive_all(arrived);
        }
        any
    }

    pub fn generation(&self) -> u64 {
        self.inner.borrow().generation
    }
}

impl<K: Clone + Eq + std::hash::Hash> Inner<K> {
    pub(crate) fn new(capacity: usize) -> Inner<K> {
        Inner { slots: HashMap::new(), capacity, generation: 0 }
    }

    /// Stores a cover that arrived.
    pub(crate) fn arrive(&mut self, path: K, slot: Slot) {
        self.arrive_all(vec![(path, slot)]);
    }

    /// Stores covers that arrived together. Evicts the least recently touched slots beyond
    /// capacity, but never one touched since the previous arrival, nor a pending read.
    pub(crate) fn arrive_all(&mut self, arrived: Vec<(K, Slot)>) {
        let frame = self.generation;
        self.generation += 1;
        for (path, slot) in arrived {
            self.slots.insert(path, (slot, frame));
        }
        while self.slots.len() > self.capacity {
            let victim = self
                .slots
                .iter()
                .filter(|(_, (slot, stamp))| *stamp < frame && !matches!(slot, Slot::Pending))
                .min_by_key(|(_, (_, stamp))| *stamp)
                .map(|(path, _)| path.clone());
            let Some(victim) = victim else { break };
            self.slots.remove(&victim);
        }
    }

    /// Bumped with every arrival.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Marks a slot as used in the current generation.
    pub(crate) fn touch(&mut self, path: &K) {
        let generation = self.generation;
        if let Some((_, stamp)) = self.slots.get_mut(path) {
            *stamp = generation;
        }
    }
}

/// Decodes `bytes` and shrinks the image to fit `px` square, as straight-alpha RGBA. Covers
/// already that small keep their size. None when the bytes aren't an image.
pub fn shrink(bytes: &[u8], px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width() > px || img.height() > px { img.thumbnail(px, px) } else { img };
    let rgba = img.into_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An `Inner` whose slots are all `Missing`, to test eviction without decoding images.
    fn missing_slots(capacity: usize, paths: &[&str]) -> Inner<PathBuf> {
        let mut inner = Inner::new(capacity);
        for p in paths {
            inner.arrive(PathBuf::from(p), Slot::Missing);
        }
        inner
    }

    fn kept(inner: &Inner<PathBuf>) -> Vec<String> {
        let mut names: Vec<String> = inner.slots.keys().map(|p| p.display().to_string()).collect();
        names.sort();
        names
    }

    #[test]
    fn covers_touched_since_the_last_arrival_survive_eviction() {
        let mut inner = missing_slots(3, &["a", "b", "c"]);
        // a, b, c are all in view: touched, so a new arrival may go over capacity but evicts none.
        for p in ["a", "b", "c"] {
            inner.touch(&PathBuf::from(p));
        }
        inner.arrive(PathBuf::from("d"), Slot::Missing);
        assert_eq!(kept(&inner), ["a", "b", "c", "d"]);
    }

    #[test]
    fn least_recently_touched_covers_are_evicted_first() {
        let mut inner = missing_slots(3, &["a", "b", "c"]);
        // Nothing touched: the oldest, "a", makes room for "d".
        inner.arrive(PathBuf::from("d"), Slot::Missing);
        assert_eq!(kept(&inner), ["b", "c", "d"]);
        // "c" is in view, so "b" goes instead of it.
        inner.touch(&PathBuf::from("c"));
        inner.arrive(PathBuf::from("e"), Slot::Missing);
        assert_eq!(kept(&inner), ["c", "d", "e"]);
    }

    #[test]
    fn songs_in_view_without_a_cover_are_not_asked_for_again() {
        let covers = Covers { inner: RefCell::new(missing_slots(3, &["a", "b", "c"])), ..Covers::synchronous(Arc::new(|| {})) };
        assert!(covers.get(&PathBuf::from("a")).is_none());
        // Room is made for "d": "a" is the oldest, but in view, so "b" goes.
        covers.inner.borrow_mut().arrive(PathBuf::from("d"), Slot::Missing);
        assert_eq!(kept(&covers.inner.borrow()), ["a", "c", "d"]);
        let generation = covers.generation();
        assert!(covers.get(&PathBuf::from("a")).is_none());
        assert_eq!(covers.generation(), generation, "nothing was read again");
    }

    #[test]
    fn a_shown_cover_is_its_own_songs_and_stays_while_checked() {
        let covers = Covers { inner: RefCell::new(Inner::new(2)), ..Covers::synchronous(Arc::new(|| {})) };
        let (a, b) = (song_beside("shown-a", Some(&png(8, 8))), song_beside("shown-b", Some(&png(9, 9))));
        assert_eq!(covers.shown(&a), None, "not asked for yet");
        let image = covers.get(&a).expect("a cover").id();
        assert_eq!(covers.shown(&a), Some(image));
        // Others arriving neither change it nor evict it, checked after each as a card in view does.
        assert!(covers.get(&b).is_some_and(|other| other.id() != image));
        for other in ["c", "d", "e"] {
            assert_eq!(covers.shown(&a), Some(image));
            covers.inner.borrow_mut().arrive(PathBuf::from(other), Slot::Missing);
        }
        assert_eq!(covers.shown(&a), Some(image));
        for song in [a, b] {
            std::fs::remove_dir_all(song.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn covers_arriving_together_never_evict_the_ones_in_view() {
        let mut inner = missing_slots(2, &["a", "b"]);
        inner.touch(&PathBuf::from("a"));
        inner.touch(&PathBuf::from("b"));
        inner.arrive_all(vec![(PathBuf::from("c"), Slot::Missing), (PathBuf::from("d"), Slot::Missing)]);
        assert_eq!(kept(&inner), ["a", "b", "c", "d"]);
    }

    #[test]
    fn pending_covers_are_never_evicted() {
        let mut inner = missing_slots(1, &[]);
        inner.slots.insert(PathBuf::from("p"), (Slot::Pending, 0));
        inner.arrive(PathBuf::from("a"), Slot::Missing);
        inner.arrive(PathBuf::from("b"), Slot::Missing);
        assert_eq!(kept(&inner), ["b", "p"]);
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 60, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// A song's path in a folder of its own, beside `cover` as its `cover.png`.
    fn song_beside(name: &str, cover: Option<&[u8]>) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("peri-covers-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(bytes) = cover {
            std::fs::write(dir.join("cover.png"), bytes).unwrap();
        }
        dir.join("song.flac")
    }

    /// Asks for `song` and drains until the workers have answered for it.
    fn load(covers: &Covers, song: &PathBuf) -> Option<Image> {
        assert!(covers.get(song).is_none(), "not known yet");
        for _ in 0..1000 {
            if covers.drain() {
                return covers.get(song);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no answer for {}", song.display());
    }

    #[test]
    fn workers_deliver_shrunk_covers_and_say_when_there_is_none() {
        let covers = Covers::new(Arc::new(|| {}));
        let (with, without) = (song_beside("with", Some(&png(960, 960))), song_beside("without", None));
        let image = load(&covers, &with).expect("the folder's cover");
        image.wait().unwrap();
        assert_eq!(image.pixels().size(), (480, 480));
        assert!(load(&covers, &without).is_none());
        for song in [with, without] {
            std::fs::remove_dir_all(song.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn large_covers_shrink_to_fit_and_small_ones_keep_their_size() {
        let (w, h, rgba) = shrink(&png(3000, 1500), THUMB_PX).unwrap();
        assert_eq!((w, h), (480, 240));
        assert_eq!(rgba.len(), 480 * 240 * 4);
        assert_eq!(&rgba[..4], &[200, 30, 60, 255]);
        assert_eq!(shrink(&png(300, 300), THUMB_PX).map(|(w, h, _)| (w, h)), Some((300, 300)));
        assert!(shrink(b"not an image", THUMB_PX).is_none());
    }
}
