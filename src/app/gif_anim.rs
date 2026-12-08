//! GIF picker media: the on-disk cache, the favourites prefetch and the
//! animated tiles.
//!
//! * **Disk cache.** Every file the picker downloads (stills and GIFs) goes
//!   through [`picker_bytes`]: read from the bounded on-disk LRU
//!   (`<cache dir>/gifs`, 100 MB, keyed by the hash of [`cache_key`]: the
//!   URL without its signature / tracking parameters, so a re-signed
//!   Discord URL or a new Giphy `cid` still hits) when present, else
//!   downloaded (at most [`FETCHES`] at a time; a 429 pauses them all for
//!   its `Retry-After`) and stored.
//! * **Tile cache.** Decoding a GIF and scaling every frame to the tile is
//!   the slow part of showing a tile, and the frames are freed when the
//!   picker closes. So the decoded tile itself is kept on disk too
//!   (`<cache dir>/gifs/tiles`, [`TILE_CACHE_CAP`], `media::gif_tile`,
//!   keyed by [`tile_key`]: the GIF's stable source plus the
//!   `Class::Picker` limits): the next open inflates it instead.
//! * **Prefetch.** A few seconds after login (and again whenever the picker
//!   opens, if that has not happened yet) the saved GIFs are loaded and the
//!   still and GIF of each are downloaded into the disk cache in the
//!   background ([`FETCHES`] at a time); the first [`PREFETCH_TILES`] are
//!   decoded into the tile cache too. The Favorites page then shows
//!   straight from disk, the first time and in later sessions.
//! * **Threads.** Blocking work (disk, decode, inflate) runs on detached
//!   threads ([`off_thread`]), never on tokio's blocking pool: quit waits
//!   for that pool. The prefetch stops between items once quit began.
//! * **Animation.** Tiles play like the official picker. The GIF rendition
//!   (Tenor's tile-sized `tinygif`, else the full GIF) is decoded off the UI
//!   thread to frames scaled to the tile ([`Class::Picker`]), at most
//!   [`DECODES`] at a time; the frame handles are made there, once, and the
//!   self-playing `ui::anim_image` widget draws them (no tick: it redraws
//!   only the visible tiles, only when their frame changes). MP4-only
//!   favourites go through the video helper's frames mode instead.
//! * **Settings.** With "Automatically play GIFs" off only the hovered tile
//!   is decoded and plays (as in the official picker); "Reduce motion"
//!   shows stills only. Tiles pause while the window is unfocused.
//! * **Memory.** Only tiles in or near the visible part of the grid are
//!   decoded; frames of tiles that scroll more than a screen away are
//!   dropped, the cache has a byte budget ([`PICKER_BUDGET`]) and closing
//!   the picker frees all of it.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use futures::StreamExt;
use iced::Task;
use tokio::sync::Semaphore;

use super::anim::{self, Anim, AnimCache, Class};
use super::message::Done;
use super::{App, Message, gifs};
use crate::media::disk_cache::DiskCache;
use crate::media::gif_tile;
use crate::media::gifv::{self, FrameSpec};
use crate::media::scratch::Scratch;
use crate::media::video;
use crate::net::model::Gif;
use crate::net::rest::RestClient;

/// Decoded picker frames kept at most (about ten tiles' worth).
pub const PICKER_BUDGET: usize = 40 * 1024 * 1024;
/// Downloads at the same time (stills, GIFs, prefetch).
pub const FETCHES: usize = 4;
/// Decodes at the same time.
pub const DECODES: usize = 2;
/// Saved GIFs prefetched at most.
pub const MAX_PREFETCH: usize = 120;
/// Saved GIFs (from the top of the Favorites page) whose decoded tile the
/// prefetch prepares (about four screens).
pub const PREFETCH_TILES: usize = 32;
/// Cap of the decoded-tile cache (a tile is about 0.2-2 MB compressed).
pub const TILE_CACHE_CAP: u64 = 120 * 1024 * 1024;
/// Disk reads / writes at the same time.
const DISK_OPS: usize = 8;
/// Wait after login before the background prefetch starts (startup work
/// and the first messages go first).
pub const WARMUP_DELAY_MS: u64 = 8_000;
/// Height of the grid's visible area (the picker minus its header).
pub const VIEW_H: f32 = 380.0;
/// Tiles this far beyond the visible area are decoded ahead of a scroll.
pub const LOAD_MARGIN: f32 = VIEW_H / 2.0;
/// Tiles farther than this from the visible area lose their frames.
pub const KEEP_MARGIN: f32 = VIEW_H;
/// Grid geometry (shared with the view).
pub const GAP: f32 = 6.0;
pub const PICKER_W: f32 = 424.0;
pub const TILE_W: f32 = (PICKER_W - 16.0 - GAP) / 2.0;

/// `Id` of the grid's scrollable.
pub const GRID_ID: &str = "gif-grid";

static FETCH_SLOTS: Semaphore = Semaphore::const_new(FETCHES);
static DECODE_SLOTS: Semaphore = Semaphore::const_new(DECODES);
static DISK_SLOTS: Semaphore = Semaphore::const_new(DISK_OPS);

/// Runs blocking `f` on its own detached thread and awaits the result
/// (`None` if the thread could not start or `f` panicked). Never tokio's
/// blocking pool: iced waits for that pool at quit. Dropping the future
/// (quit, picker closed) leaves the thread to finish its bounded work
/// alone; nobody joins it.
pub async fn off_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("gif-picker".into())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .ok()?;
    rx.await.ok()
}

/// Query parameters that change between two URLs of the same file:
/// Discord's attachment signature (re-signed every day) and Giphy's
/// per-search tracking.
const VOLATILE_PARAMS: [&str; 7] = ["ex", "is", "hm", "cid", "ep", "rid", "ct"];

/// The disk-cache key of a picker URL: the URL without its fragment and
/// without the volatile parameters of Discord and Giphy hosts, so the same
/// file keeps one entry. Other hosts keep their query (it may pick the
/// file). Unparsable URLs are their own key.
pub fn cache_key(url: &str) -> String {
    let Ok(mut u) = url::Url::parse(url) else {
        return url.to_owned();
    };
    u.set_fragment(None);
    let host = u.host_str().unwrap_or_default().to_ascii_lowercase();
    let volatile = host.ends_with(".discordapp.net")
        || host.ends_with(".discordapp.com")
        || host == "giphy.com"
        || host.ends_with(".giphy.com");
    if volatile && u.query().is_some() {
        let kept: Vec<(String, String)> = u
            .query_pairs()
            .filter(|(k, _)| !VOLATILE_PARAMS.contains(&k.as_ref()))
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        if kept.is_empty() {
            u.set_query(None);
        } else {
            u.query_pairs_mut().clear().extend_pairs(kept);
        }
    }
    u.into()
}

/// The identity of a GIF for its decoded tile: its saved file (the one
/// favourites keep), else its GIF, else its page.
fn stable_source(g: &Gif) -> &str {
    [&g.src, &g.gif_src, &g.url]
        .into_iter()
        .find(|s| !s.is_empty())
        .map_or("", String::as_str)
}

/// The tile-cache key of `g`: its stable source (see [`cache_key`]) and
/// the limits the tile was decoded under, so a change of tile size or
/// budget never serves an old tile.
pub fn tile_key(g: &Gif) -> String {
    let lim = Class::Picker.limits();
    format!(
        "tile/v1/{}x{}x{}/{}",
        lim.target_width,
        lim.max_frames,
        lim.max_bytes,
        cache_key(stable_source(g))
    )
}

/// A Discord media-proxy rendition of `url` scaled to `w` x `h` (the proxy
/// keeps GIFs animated): media-proxy and `images-ext` URLs get
/// `width`/`height`, CDN attachments move to the proxy. Signature
/// parameters are kept (the proxy needs them). `None` for other hosts.
pub fn discord_rendition(url: &str, w: u32, h: u32) -> Option<String> {
    let mut u = url::Url::parse(url).ok()?;
    if u.scheme() != "https" {
        return None;
    }
    let host = u.host_str()?.to_ascii_lowercase();
    let proxied = host == "media.discordapp.net"
        || (host.starts_with("images-ext-") && host.ends_with(".discordapp.net"));
    let attachment = host == "cdn.discordapp.com"
        && (u.path().starts_with("/attachments/")
            || u.path().starts_with("/ephemeral-attachments/"));
    if attachment {
        u.set_host(Some("media.discordapp.net")).ok()?;
    } else if !proxied {
        return None;
    }
    let kept: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| !matches!(k.as_ref(), "width" | "height" | "format" | "quality"))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    u.query_pairs_mut()
        .clear()
        .extend_pairs(kept)
        .append_pair("width", &w.max(1).to_string())
        .append_pair("height", &h.max(1).to_string());
    Some(u.into())
}

/// The tile-sized rendition size of `g` (tile width, its aspect ratio).
pub fn tile_size(g: &Gif) -> (u32, u32) {
    let w = TILE_W.round() as u32;
    let h = (u64::from(w) * u64::from(g.height.max(1)) / u64::from(g.width.max(1))).max(1);
    (w, u32::try_from(h).unwrap_or(u32::MAX).min(4 * w))
}

/// A tile's place in the two-column masonry grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    pub col: usize,
    pub y: f32,
    pub h: f32,
}

/// Height of `g`'s tile at `tile_w`.
pub fn tile_height(g: &Gif, tile_w: f32) -> f32 {
    (tile_w * g.height as f32 / g.width.max(1) as f32).clamp(60.0, 320.0)
}

/// Places each GIF in the shorter column, like the view does.
pub fn masonry(gifs: &[Gif], tile_w: f32, gap: f32) -> Vec<Tile> {
    let mut heights = [0.0f32; 2];
    gifs.iter()
        .map(|g| {
            let h = tile_height(g, tile_w);
            let col = usize::from(heights[1] < heights[0]);
            let t = Tile {
                col,
                y: heights[col],
                h,
            };
            heights[col] += h + gap;
            t
        })
        .collect()
}

/// Indices of the tiles within `margin` of the visible area at `scroll_y`.
pub fn near_view(tiles: &[Tile], scroll_y: f32, margin: f32) -> Vec<usize> {
    let top = scroll_y - margin;
    let bottom = scroll_y + VIEW_H + margin;
    tiles
        .iter()
        .enumerate()
        .filter(|(_, t)| t.y + t.h >= top && t.y <= bottom)
        .map(|(i, _)| i)
        .collect()
}

/// Where a tile's animation comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A GIF (or animated WebP), decoded in-process.
    Image(String),
    /// An MP4, decoded by the video helper's frames mode.
    Mp4(String),
}

/// A Giphy rendition of a Giphy media URL (`/media/<id>/<file>`).
pub fn giphy_variant(src: &str, file: &str) -> Option<String> {
    let mut u = url::Url::parse(src).ok()?;
    if u.scheme() != "https" || !u.host_str()?.ends_with("giphy.com") {
        return None;
    }
    let mut segs: Vec<String> = u.path_segments()?.map(str::to_owned).collect();
    let media = segs.iter().position(|s| s == "media")?;
    if segs.len() < media + 3 {
        return None;
    }
    let last = segs.len() - 1;
    segs[last] = file.to_owned();
    u.set_path(&segs.join("/"));
    u.set_query(None);
    Some(u.into())
}

/// Sources to try for a tile's animation, best first: Tenor's tile-sized
/// GIF, the GIF the API gave, Giphy's 200 px GIF, then the MP4.
pub fn anim_sources(g: &Gif) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    let mut push = |s: Source| {
        if !out.contains(&s) {
            out.push(s);
        }
    };
    let urls = [&g.gif_src, &g.src, &g.preview];
    if let Some(t) = urls
        .iter()
        .find_map(|u| gifs::tenor_variant(u, "AAAAM", "gif"))
    {
        push(Source::Image(t));
    }
    if let Some(t) = urls.iter().find_map(|u| giphy_variant(u, "200w.gif")) {
        push(Source::Image(t));
    }
    let path = |u: &str| u.split(['?', '#']).next().unwrap_or(u).to_ascii_lowercase();
    if !g.gif_src.is_empty() && !path(&g.gif_src).ends_with(".png") {
        // A GIF saved from a message: the proxy's tile-sized copy first
        // (a fraction of the bytes and of the decode), the file itself as
        // the fallback.
        let (w, h) = tile_size(g);
        if let Some(r) = discord_rendition(&g.gif_src, w, h) {
            push(Source::Image(r));
        }
        push(Source::Image(g.gif_src.clone()));
    }
    if path(&g.src).ends_with(".mp4") {
        push(Source::Mp4(g.src.clone()));
    }
    out
}

/// The bytes of a picker file: from the disk cache, else downloaded (at
/// most [`FETCHES`] at a time) and stored there.
pub async fn picker_bytes(
    rest: &RestClient,
    disk: Option<&DiskCache>,
    url: &str,
) -> Result<Vec<u8>, String> {
    let key = cache_key(url);
    if let Some(d) = disk
        && let Some(b) = disk_get(d, &key).await
    {
        return Ok(b);
    }
    let bytes = {
        let _slot = FETCH_SLOTS.acquire().await.map_err(|e| e.to_string())?;
        rest.fetch_picker_media(url)
            .await
            .map_err(|e| e.to_string())?
    };
    if let Some(d) = disk {
        let (d2, b) = (d.clone(), bytes.clone());
        let _slot = DISK_SLOTS.acquire().await.map_err(|e| e.to_string())?;
        let _ = off_thread(move || d2.put(&key, &b)).await;
    }
    Ok(bytes)
}

/// A disk-cache read off the UI thread (at most [`DISK_OPS`] at a time).
async fn disk_get(d: &DiskCache, key: &str) -> Option<Vec<u8>> {
    let (d, key) = (d.clone(), key.to_owned());
    let _slot = DISK_SLOTS.acquire().await.ok()?;
    off_thread(move || d.get(&key)).await.flatten()
}

/// Whether the disk cache holds `key` (without touching it).
async fn disk_has(d: &DiskCache, key: &str) -> bool {
    let (d, key) = (d.clone(), key.to_owned());
    let Ok(_slot) = DISK_SLOTS.acquire().await else {
        return false;
    };
    off_thread(move || d.contains(&key)).await.unwrap_or(false)
}

/// The tile file of a decoded animation (its frames' pixels).
pub fn tile_bytes(a: &Anim) -> Option<Vec<u8>> {
    let frames = a.frames.iter().map(|f| match &f.handle {
        iced::widget::image::Handle::Rgba {
            width,
            height,
            pixels,
            ..
        } => Some((*width, *height, pixels.as_ref(), f.delay)),
        _ => None,
    });
    let frames: Option<Vec<_>> = frames.collect();
    gif_tile::encode(frames?)
}

/// An animation from a tile file, if it is valid under the picker limits.
pub fn anim_from_tile(bytes: &[u8]) -> Option<Anim> {
    let lim = Class::Picker.limits();
    let frames = gif_tile::decode(bytes, lim.max_frames, lim.max_bytes)?;
    if frames.len() < 2 {
        return None;
    }
    Some(anim::from_rgba_frames(frames))
}

/// Where decoded tiles are kept.
#[derive(Debug, Clone)]
pub struct TileStore {
    pub disk: DiskCache,
    pub key: String,
}

impl TileStore {
    /// The tile cache next to the picker's file cache.
    pub fn of(files: &DiskCache, g: &Gif) -> Self {
        Self {
            disk: DiskCache::new(files.dir().join("tiles"), TILE_CACHE_CAP),
            key: tile_key(g),
        }
    }

    async fn load(&self) -> Option<Anim> {
        let (d, key) = (self.disk.clone(), self.key.clone());
        let _slot = DISK_SLOTS.acquire().await.ok()?;
        off_thread(move || d.get(&key).and_then(|b| anim_from_tile(&b)))
            .await
            .flatten()
    }

    async fn has(&self) -> bool {
        disk_has(&self.disk, &self.key).await
    }

    /// Writes `a` (encoded off the UI thread; best effort).
    async fn store(&self, a: Arc<Anim>) {
        let (d, key) = (self.disk.clone(), self.key.clone());
        let Ok(_slot) = DISK_SLOTS.acquire().await else {
            return;
        };
        let _ = off_thread(move || {
            if let Some(b) = tile_bytes(&a) {
                d.put(&key, &b);
            }
        })
        .await;
    }
}

/// What the helper keeps of an MP4 tile.
pub fn picker_spec() -> FrameSpec {
    let lim = Class::Picker.limits();
    FrameSpec {
        max_w: lim.target_width,
        max_h: 400,
        max_frames: lim.max_frames as u32,
        max_bytes: lim.max_bytes as u64,
        // Tiles are drawn 1:1 (see `Class::Picker`).
        min_scale: 100,
    }
}

/// Decodes the first source that works.
/// Decodes the first source that works: the decoded tile from the tile
/// cache when there, else from the files (then stored as a tile).
pub async fn load_anim(
    rest: RestClient,
    disk: Option<DiskCache>,
    tiles: Option<TileStore>,
    sources: Vec<Source>,
    scratch_dir: PathBuf,
) -> Option<Arc<Anim>> {
    if let Some(t) = &tiles
        && let Some(a) = t.load().await
    {
        return Some(Arc::new(a));
    }
    let a = decode_sources(&rest, disk.as_ref(), sources, &scratch_dir).await?;
    if let Some(t) = &tiles {
        t.store(a.clone()).await;
    }
    Some(a)
}

/// Downloads (or reads from disk) and decodes the first source that works.
async fn decode_sources(
    rest: &RestClient,
    disk: Option<&DiskCache>,
    sources: Vec<Source>,
    scratch_dir: &std::path::Path,
) -> Option<Arc<Anim>> {
    for s in sources {
        let anim = match s {
            Source::Image(url) => {
                let Ok(bytes) = picker_bytes(rest, disk, &url).await else {
                    continue;
                };
                let _slot = DECODE_SLOTS.acquire().await.ok()?;
                off_thread(move || anim::decode(&bytes, &Class::Picker.limits()).ok())
                    .await
                    .flatten()
            }
            Source::Mp4(url) => mp4_anim(rest, disk, &url, scratch_dir).await,
        };
        if let Some(a) = anim {
            return Some(Arc::new(a));
        }
    }
    None
}

/// An MP4 tile through the helper's frames mode (the cached file is read
/// in place; without a disk cache a scratch copy is used).
async fn mp4_anim(
    rest: &RestClient,
    disk: Option<&DiskCache>,
    url: &str,
    scratch_dir: &std::path::Path,
) -> Option<Anim> {
    let helper = video::helper_path()?;
    let bytes = picker_bytes(rest, disk, url).await.ok()?;
    let cached = disk
        .map(|d| d.path_of(&cache_key(url)))
        .filter(|p| p.is_file());
    let dir = scratch_dir.to_owned();
    let _slot = DECODE_SLOTS.acquire().await.ok()?;
    off_thread(move || {
        let frames = match cached {
            Some(path) => gifv::decode_with(&helper, &path, picker_spec()),
            None => {
                let (scratch, mut file) = Scratch::create(&dir, "mp4").ok()?;
                std::io::Write::write_all(&mut file, &bytes).ok()?;
                drop(file);
                let r = gifv::decode_with(&helper, scratch.path(), picker_spec());
                drop(scratch);
                r
            }
        };
        frames.ok().map(anim::from_rgba_frames)
    })
    .await
    .flatten()
}

/// Downloads the still and the GIF of each saved GIF into the disk cache
/// (skipping what is there) and decodes the first [`PREFETCH_TILES`] into
/// the tile cache. Stops between items once quit began. Returns how many
/// files were fetched or tiles made.
pub async fn prefetch(
    rest: RestClient,
    disk: DiskCache,
    favorites: Vec<Gif>,
    scratch_dir: PathBuf,
) -> usize {
    futures::stream::iter(favorites.into_iter().take(MAX_PREFETCH).enumerate())
        .map(|(i, g)| {
            let (rest, disk, dir) = (rest.clone(), disk.clone(), scratch_dir.clone());
            async move {
                if crate::shutdown::is_quitting() {
                    return 0;
                }
                let mut done = 0;
                let tiles = (i < PREFETCH_TILES).then(|| TileStore::of(&disk, &g));
                let have_tile = match &tiles {
                    Some(t) => t.has().await,
                    None => false,
                };
                let stills = gifs::thumb_sources(&g);
                let images: Vec<String> = anim_sources(&g)
                    .into_iter()
                    .filter_map(|s| match s {
                        Source::Image(u) => Some(u),
                        Source::Mp4(_) => None,
                    })
                    .collect();
                // The first source of each kind that downloads is the one
                // the picker will ask for. With the tile ready, its GIF is
                // never read again: only the still is fetched.
                let groups = if have_tile {
                    vec![stills]
                } else {
                    vec![stills, images]
                };
                for group in groups {
                    for url in group {
                        if disk_has(&disk, &cache_key(&url)).await {
                            break;
                        }
                        if crate::shutdown::is_quitting() {
                            return done;
                        }
                        if picker_bytes(&rest, Some(&disk), &url).await.is_ok() {
                            done += 1;
                            break;
                        }
                    }
                }
                if let Some(t) = tiles.filter(|_| !have_tile)
                    && !crate::shutdown::is_quitting()
                    && let Some(a) =
                        decode_sources(&rest, Some(&disk), anim_sources(&g), &dir).await
                {
                    t.store(a).await;
                    done += 1;
                }
                done
            }
        })
        .buffer_unordered(FETCHES)
        .fold(0, |a, b| async move { a + b })
        .await
}

/// The picker's decoded tile animations.
#[derive(Debug)]
pub struct PickerAnims {
    pub cache: AnimCache,
    /// Scroll offset of the grid (logical px from the top).
    pub scroll_y: f32,
    /// The tile under the pointer (with GIF autoplay off only it plays).
    pub hovered: Option<String>,
}

impl Default for PickerAnims {
    fn default() -> Self {
        Self {
            cache: AnimCache::new(PICKER_BUDGET),
            scroll_y: 0.0,
            hovered: None,
        }
    }
}

impl PickerAnims {
    pub fn get(&self, url: &str) -> Option<&Arc<Anim>> {
        self.cache.get(url)
    }

    /// Frees every frame (the picker closed).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Keeps the frames of `keep` only.
    pub fn retain(&mut self, keep: &HashSet<String>) {
        self.cache.retain(|k| keep.contains(k));
    }
}

impl App {
    /// Every tile plays: "Automatically play GIFs" on and motion on.
    /// With autoplay off a tile plays only while hovered, like the
    /// official picker; "Reduce motion" stops all of them.
    pub fn picker_autoplay(&self) -> bool {
        self.prefs.autoplay_gifs && !self.prefs.reduce_motion
    }

    /// Whether the tile of `url` plays now (the window must be focused).
    pub fn picker_playing(&self, url: &str) -> bool {
        !self.prefs.reduce_motion
            && self.window_focused
            && (self.picker_autoplay() || self.gif_anims.hovered.as_deref() == Some(url))
    }

    /// Tiles that may hold frames now, from the near-view `candidates`.
    fn picker_wanted<'a>(&self, candidates: impl Iterator<Item = &'a str>) -> HashSet<String> {
        let auto = self.picker_autoplay();
        candidates
            .filter(|u| auto || self.gif_anims.hovered.as_deref() == Some(*u))
            .map(str::to_owned)
            .collect()
    }

    /// The decoded animation of a picker tile, if ready.
    pub fn gif_anim(&self, url: &str) -> Option<&Arc<Anim>> {
        if self.prefs.reduce_motion {
            return None;
        }
        self.gif_anims.get(url)
    }

    /// The GIFs the picker grid shows now (empty on the home tiles).
    pub fn picker_grid(&self) -> Vec<Gif> {
        let Some(p) = &self.gif_picker else {
            return Vec::new();
        };
        match (p.searching(), p.page) {
            (false, gifs::GifPage::Home) => Vec::new(),
            (false, gifs::GifPage::Favorites) => self.gif_favorites.items(),
            _ => p.results.clone(),
        }
    }

    /// Drops the frames of tiles far from view and decodes the ones near
    /// it that are missing.
    pub(super) fn request_gif_anims(&mut self) -> Task<Message> {
        if self.gif_picker.is_none() || self.prefs.reduce_motion {
            self.gif_anims.clear();
            return Task::none();
        }
        let grid = self.picker_grid();
        let tiles = masonry(&grid, TILE_W, GAP);
        let scroll = self.gif_anims.scroll_y;
        let keep = self.picker_wanted(
            near_view(&tiles, scroll, KEEP_MARGIN)
                .into_iter()
                .map(|i| grid[i].url.as_str()),
        );
        self.gif_anims.retain(&keep);
        let load = self.picker_wanted(
            near_view(&tiles, scroll, LOAD_MARGIN)
                .into_iter()
                .map(|i| grid[i].url.as_str()),
        );
        let now = Instant::now();
        let mut tasks = Vec::new();
        for i in near_view(&tiles, scroll, LOAD_MARGIN) {
            let g = &grid[i];
            if !load.contains(&g.url) || !self.gif_anims.cache.want(&g.url, now) {
                continue;
            }
            let key = g.url.clone();
            if self.cfg.mock {
                let n = crate::mock::gif_number(&g.url);
                tasks.push(Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            n.and_then(crate::mock::gif_anim).map(Arc::new)
                        })
                        .await
                        .ok()
                        .flatten()
                    },
                    move |anim| Message::Done(Done::GifAnim { key, anim }),
                ));
                continue;
            }
            let rest = self.rest.clone();
            let disk = self.gif_disk.clone();
            let tiles = disk.as_ref().map(|d| TileStore::of(d, g));
            let sources = anim_sources(g);
            let dir = self.video_dir();
            tasks.push(Task::perform(
                load_anim(rest, disk, tiles, sources, dir),
                move |anim| Message::Done(Done::GifAnim { key, anim }),
            ));
        }
        Task::batch(tasks)
    }

    /// A tile animation finished decoding. Kept only if the picker still
    /// shows that tile near the visible area.
    pub(super) fn on_gif_anim(&mut self, key: String, anim: Option<Arc<Anim>>) -> Task<Message> {
        let wanted = self.gif_picker.is_some() && !self.prefs.reduce_motion && {
            let grid = self.picker_grid();
            let tiles = masonry(&grid, TILE_W, GAP);
            self.picker_wanted(
                near_view(&tiles, self.gif_anims.scroll_y, KEEP_MARGIN)
                    .into_iter()
                    .map(|i| grid[i].url.as_str()),
            )
            .contains(&key)
        };
        match anim {
            Some(a) if wanted => self.gif_anims.cache.insert(key, a, Class::Picker),
            Some(_) => self.gif_anims.cache.forget(&key),
            None => self.gif_anims.cache.mark_failed(&key, Instant::now()),
        }
        Task::none()
    }

    /// The pointer entered (`Some`) or left a tile.
    pub(super) fn on_gif_hover(
        &mut self,
        enter: Option<String>,
        left: Option<String>,
    ) -> Task<Message> {
        match (enter, left) {
            (Some(u), _) => self.gif_anims.hovered = Some(u),
            // A late leave of another tile does not cancel the hover.
            (None, Some(u)) if self.gif_anims.hovered.as_deref() == Some(u.as_str()) => {
                self.gif_anims.hovered = None;
            }
            _ => return Task::none(),
        }
        if self.picker_autoplay() {
            Task::none()
        } else {
            self.request_gif_anims()
        }
    }

    /// The grid scrolled to `y`.
    pub(super) fn on_gif_scrolled(&mut self, y: f32) -> Task<Message> {
        let old = self.gif_anims.scroll_y;
        self.gif_anims.scroll_y = y.max(0.0);
        // Re-plan only when the view moved by a good part of a tile.
        if (old - y).abs() < 24.0 {
            return Task::none();
        }
        self.request_gif_anims()
    }

    /// Starts the one-per-session prefetch of the saved GIFs (once they are
    /// known; see [`Self::warm_gif_favorites`]).
    pub(super) fn prefetch_gif_favorites(&mut self) -> Task<Message> {
        if self.gif_prefetched || self.cfg.mock || crate::shutdown::is_quitting() {
            return Task::none();
        }
        let Some(disk) = self.gif_disk.clone() else {
            return Task::none();
        };
        let favorites = self.gif_favorites.items();
        if self.gif_favorites.list.is_none() {
            return Task::none();
        }
        self.gif_prefetched = true;
        let rest = self.rest.clone();
        let dir = self.video_dir();
        Task::perform(prefetch(rest, disk, favorites, dir), |n| {
            Message::Done(Done::GifPrefetched(n))
        })
    }

    /// The background warm-up after login: loads the saved GIFs (their
    /// answer starts [`Self::prefetch_gif_favorites`]), so even the first
    /// open of the picker in a session shows them from disk.
    pub(super) fn warm_gif_favorites(&mut self) -> Task<Message> {
        if self.gif_prefetched || self.gif_disk.is_none() || crate::shutdown::is_quitting() {
            return Task::none();
        }
        if self.gif_favorites.list.is_some() {
            return self.prefetch_gif_favorites();
        }
        self.load_gif_favorites()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gif(n: u32, w: u32, h: u32) -> Gif {
        Gif {
            url: format!("https://tenor.com/view/{n}"),
            preview: format!("https://media.tenor.com/RrKz-Y2kmFUAAAAe/c{n}.png"),
            gif_src: format!("https://media.tenor.com/RrKz-Y2kmFUAAAAC/c{n}.gif"),
            src: format!("https://media.tenor.com/RrKz-Y2kmFUAAAPo/c{n}.mp4"),
            width: w,
            height: h,
        }
    }

    #[test]
    fn masonry_fills_the_shorter_column() {
        let gifs = [gif(1, 200, 200), gif(2, 200, 100), gif(3, 200, 100)];
        let t = masonry(&gifs, 200.0, 6.0);
        assert_eq!(
            t[0],
            Tile {
                col: 0,
                y: 0.0,
                h: 200.0
            }
        );
        assert_eq!(
            t[1],
            Tile {
                col: 1,
                y: 0.0,
                h: 100.0
            }
        );
        assert_eq!(
            t[2],
            Tile {
                col: 1,
                y: 106.0,
                h: 100.0
            }
        );
    }

    #[test]
    fn only_tiles_near_the_view_are_kept() {
        let gifs: Vec<Gif> = (0..40).map(|n| gif(n, 200, 200)).collect();
        let t = masonry(&gifs, 200.0, 6.0);
        // At the top: the first rows (two columns of 206 px rows).
        let top = near_view(&t, 0.0, 0.0);
        assert!(top.contains(&0) && top.contains(&1) && !top.contains(&10));
        // Far down: the first tiles are gone.
        let down = near_view(&t, 2000.0, KEEP_MARGIN);
        assert!(!down.contains(&0) && down.contains(&20));
        // The load band is inside the keep band: nothing is decoded only
        // to be dropped at once.
        let load: HashSet<_> = near_view(&t, 900.0, LOAD_MARGIN).into_iter().collect();
        let keep: HashSet<_> = near_view(&t, 900.0, KEEP_MARGIN).into_iter().collect();
        assert!(load.is_subset(&keep));
    }

    #[test]
    fn sources_prefer_the_tile_sized_gif_then_fall_back() {
        let s = anim_sources(&gif(1, 200, 200));
        assert_eq!(
            s,
            vec![
                Source::Image("https://media.tenor.com/RrKz-Y2kmFUAAAAM/c1.gif".into()),
                Source::Image("https://media.tenor.com/RrKz-Y2kmFUAAAAC/c1.gif".into()),
                Source::Mp4("https://media.tenor.com/RrKz-Y2kmFUAAAPo/c1.mp4".into()),
            ]
        );
        // A saved Giphy MP4: its 200 px GIF, then the MP4.
        let g = Gif {
            url: "https://giphy.com/gifs/x".into(),
            preview: String::new(),
            gif_src: String::new(),
            src: "https://media2.giphy.com/media/abc123/giphy.mp4?cid=1".into(),
            width: 1,
            height: 1,
        };
        assert_eq!(
            anim_sources(&g),
            vec![
                Source::Image("https://media2.giphy.com/media/abc123/200w.gif".into()),
                Source::Mp4("https://media2.giphy.com/media/abc123/giphy.mp4?cid=1".into()),
            ]
        );
        assert_eq!(
            giphy_variant("https://example.com/media/a/b.mp4", "x"),
            None
        );
        assert_eq!(giphy_variant("https://giphy.com/x.mp4", "x"), None);
    }

    #[test]
    fn cache_keys_survive_resigning_and_tracking_params() {
        // A Discord attachment re-signed the next day keeps its key; the
        // proxy's size parameters still pick a different file.
        let a = "https://media.discordapp.net/attachments/1/2/cat.gif?ex=65&is=64&hm=ab&width=201&height=150";
        let b = "https://media.discordapp.net/attachments/1/2/cat.gif?ex=99&is=98&hm=cd&width=201&height=150";
        assert_eq!(cache_key(a), cache_key(b));
        assert_eq!(
            cache_key(a),
            "https://media.discordapp.net/attachments/1/2/cat.gif?width=201&height=150"
        );
        assert_ne!(
            cache_key(a),
            cache_key("https://media.discordapp.net/attachments/1/2/cat.gif?ex=65")
        );
        // Giphy's per-search tracking.
        assert_eq!(
            cache_key(
                "https://media2.giphy.com/media/abc/giphy.mp4?cid=1&ep=v1&rid=giphy.mp4&ct=g"
            ),
            "https://media2.giphy.com/media/abc/giphy.mp4"
        );
        // Other hosts keep their query (it may select the file); fragments go.
        assert_eq!(
            cache_key("https://media.tenor.com/x/y.gif?a=1#frag"),
            "https://media.tenor.com/x/y.gif?a=1"
        );
        assert_eq!(cache_key("not a url"), "not a url");
        // Deterministic: the same URL always gives the same key.
        assert_eq!(cache_key(a), cache_key(a));
    }

    #[test]
    fn tile_keys_follow_the_gif_and_the_limits() {
        let g = gif(1, 200, 200);
        let key = tile_key(&g);
        assert_eq!(key, tile_key(&g.clone()));
        let lim = Class::Picker.limits();
        assert!(key.starts_with(&format!(
            "tile/v1/{}x{}x{}/",
            lim.target_width, lim.max_frames, lim.max_bytes
        )));
        assert!(key.ends_with(&g.src));
        assert_ne!(key, tile_key(&gif(2, 200, 200)));
        // A saved GIF whose signature changed is the same tile.
        let mut s1 = gif(3, 200, 200);
        s1.src = "https://media.discordapp.net/attachments/1/2/a.gif?ex=1&is=2&hm=3".into();
        let mut s2 = s1.clone();
        s2.src = "https://media.discordapp.net/attachments/1/2/a.gif?ex=7&is=8&hm=9".into();
        assert_eq!(tile_key(&s1), tile_key(&s2));
    }

    #[test]
    fn discord_gifs_use_the_tile_sized_proxy_copy_first() {
        assert_eq!(
            discord_rendition(
                "https://cdn.discordapp.com/attachments/1/2/a.gif?ex=1&is=2&hm=3",
                201,
                100
            )
            .as_deref(),
            Some(
                "https://media.discordapp.net/attachments/1/2/a.gif?ex=1&is=2&hm=3&width=201&height=100"
            )
        );
        assert_eq!(
            discord_rendition(
                "https://images-ext-1.discordapp.net/external/x/https/e.com/a.gif?width=999&format=webp",
                201,
                100
            )
            .as_deref(),
            Some("https://images-ext-1.discordapp.net/external/x/https/e.com/a.gif?width=201&height=100")
        );
        assert_eq!(
            discord_rendition("https://media.tenor.com/a/b.gif", 1, 1),
            None
        );
        assert_eq!(
            discord_rendition("https://cdn.discordapp.com/avatars/1/a.gif", 1, 1),
            None
        );
        assert_eq!(
            discord_rendition("http://media.discordapp.net/a.gif", 1, 1),
            None
        );

        // A favourite saved from a message (format IMAGE: still, GIF and
        // file are one URL).
        let src = "https://media.discordapp.net/attachments/1/2/a.gif?ex=1&is=2&hm=3";
        let g = Gif {
            url: src.into(),
            preview: src.into(),
            gif_src: src.into(),
            src: src.into(),
            width: 400,
            height: 200,
        };
        let small = format!("{src}&width=201&height=100");
        assert_eq!(
            anim_sources(&g),
            vec![Source::Image(small.clone()), Source::Image(src.into())]
        );
        assert_eq!(gifs::thumb_sources(&g), vec![small, src.to_owned()]);
        // Tenor keeps its own small renditions; nothing is proxied.
        let t = gif(1, 200, 200);
        assert!(gifs::thumb_sources(&t)[0].ends_with("AAAAe/c1.png"));
        assert!(
            anim_sources(&t)
                .iter()
                .all(|s| !matches!(s, Source::Image(u) if u.contains("discordapp")))
        );
        // Giphy: the 200 px still, never the full GIF first.
        let gi = Gif {
            url: "https://giphy.com/gifs/x".into(),
            preview: String::new(),
            gif_src: String::new(),
            src: "https://media2.giphy.com/media/abc123/giphy.mp4?cid=1".into(),
            width: 1,
            height: 1,
        };
        assert_eq!(
            gifs::thumb_sources(&gi),
            vec!["https://media2.giphy.com/media/abc123/200w_s.gif".to_owned()]
        );
    }

    fn test_anim(frames: usize, w: u32, h: u32) -> Anim {
        anim::from_rgba_frames(
            (0..frames)
                .map(|n| {
                    let px: Vec<u8> = (0..w * h * 4)
                        .map(|i| ((i / 4) as usize * 7 + n * 13) as u8)
                        .collect();
                    (w, h, px, std::time::Duration::from_millis(40))
                })
                .collect(),
        )
    }

    #[test]
    fn decoded_tiles_round_trip_through_the_tile_cache() {
        let a = test_anim(5, 201, 120);
        let bytes = tile_bytes(&a).unwrap();
        let b = anim_from_tile(&bytes).unwrap();
        assert_eq!(b.frames.len(), 5);
        assert_eq!(b.size, a.size);
        assert_eq!(b.total, a.total);
        assert_eq!(tile_bytes(&b).unwrap(), bytes);
        // Through the disk cache, under the tile key.
        let dir = std::env::temp_dir().join(format!("ferrocord-tiles-{}", fastrand::u64(..)));
        let files = DiskCache::new(&dir, 1 << 30);
        let store = TileStore::of(&files, &gif(1, 200, 120));
        assert!(store.disk.dir().starts_with(&dir));
        store.disk.put(&store.key, &bytes);
        let back = store.disk.get(&store.key).and_then(|b| anim_from_tile(&b));
        assert_eq!(back.map(|a| a.frames.len()), Some(5));
        let _ = std::fs::remove_dir_all(&dir);
        // A still (one frame) or garbage is never a tile.
        assert!(anim_from_tile(&tile_bytes(&test_anim(1, 4, 4)).unwrap()).is_none());
        assert!(anim_from_tile(b"GIF89a").is_none());
    }

    /// Time to get every tile of the first Favorites screen ready on a
    /// re-open, before (decode each GIF from the disk cache, the old path)
    /// and after (inflate the decoded tile). Run with
    /// `cargo test --release gif_tile_timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing measurement, not a check"]
    fn gif_tile_timing() {
        use image::codecs::gif::{GifEncoder, Repeat};
        use std::time::Instant;
        // Two kinds of saved GIF: Tenor's tile-sized `tinygif` and a GIF
        // saved from a message (full size), 12 tiles each (a screen and a
        // half of the grid).
        let make = |w: u32, h: u32, frames: u32| {
            let mut out = Vec::new();
            {
                let mut enc = GifEncoder::new_with_speed(&mut out, 30);
                enc.set_repeat(Repeat::Infinite).unwrap();
                for n in 0..frames {
                    let img = image::RgbaImage::from_fn(w, h, |x, y| {
                        let v = ((x * 3 + y * 5 + n * 11) % 251) as u8;
                        image::Rgba([v, v.wrapping_mul(3), 255 - v, 255])
                    });
                    enc.encode_frame(image::Frame::from_parts(
                        img,
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(50, 1),
                    ))
                    .unwrap();
                }
            }
            out
        };
        for (label, w, h, frames) in [
            ("tinygif 220x124", 220, 124, 40),
            ("full GIF 498x280", 498, 280, 60),
        ] {
            let gif_bytes = make(w, h, frames);
            let lim = Class::Picker.limits();
            let n = 12;
            let t0 = Instant::now();
            let anims: Vec<Anim> = (0..n)
                .map(|_| anim::decode(&gif_bytes, &lim).unwrap())
                .collect();
            let decode = t0.elapsed();
            let tiles: Vec<Vec<u8>> = anims.iter().map(|a| tile_bytes(a).unwrap()).collect();
            let t1 = Instant::now();
            for t in &tiles {
                assert!(anim_from_tile(t).is_some());
            }
            let inflate = t1.elapsed();
            eprintln!(
                "{label}: source {} KB, tile {} KB; {n} tiles: decode {:?} (per tile {:?}), tile cache {:?} (per tile {:?})",
                gif_bytes.len() / 1024,
                tiles[0].len() / 1024,
                decode,
                decode / n,
                inflate,
                inflate / n
            );
        }
    }

    #[test]
    fn picker_cache_is_bounded_and_cleared() {
        let mut p = PickerAnims::default();
        let frame = || {
            anim::from_rgba_frames(vec![
                (
                    512,
                    512,
                    vec![0u8; 512 * 512 * 4],
                    std::time::Duration::from_millis(50),
                ),
                (
                    512,
                    512,
                    vec![0u8; 512 * 512 * 4],
                    std::time::Duration::from_millis(50),
                ),
            ])
        };
        for n in 0..40 {
            p.cache
                .insert(format!("k{n}"), Arc::new(frame()), Class::Picker);
        }
        assert!(p.cache.bytes() <= PICKER_BUDGET);
        let keep: HashSet<String> = ["k39".to_owned()].into();
        p.retain(&keep);
        assert_eq!(p.cache.len(), 1);
        p.scroll_y = 50.0;
        p.clear();
        assert!(p.cache.is_empty() && p.scroll_y == 0.0);
    }
}
