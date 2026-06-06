use std::{
    collections::{BTreeMap, HashMap, HashSet},
    env,
    fs,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::Child,
    sync::mpsc,
    thread::{self, sleep},
    time::{Duration, Instant},
};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use image::{DynamicImage, GenericImageView};
use lofty::{
    file::AudioFile, picture::PictureType, prelude::TaggedFileExt, probe::Probe, tag::Accessor,
};
use ratatui::{
    DefaultTerminal, Frame,
    buffer::Buffer,
    layout::{Alignment, Constraint, Direction, Layout, Margin, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, Paragraph, StatefulWidget, Widget},
};
use ratatui_image::{
    Resize, StatefulImage,
    picker::{Picker, ProtocolType},
    protocol::StatefulProtocol,
};
use serde::{Deserialize, Serialize};
use rand::seq::SliceRandom;
use serde_json::Value;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use walkdir::WalkDir;

const INDEX_FILE: &str = "russy_library.bin";
const UI_STATE_FILE: &str = "russy_state.json";
const ART_PADDING: u16 = 0;
const ENABLE_ARTWORK: bool = true;
const COLOR_STATUS_BG: Color = Color::Rgb(28, 30, 34);
const COLOR_STATUS_FG: Color = Color::Rgb(232, 230, 220);
const COLOR_STATUS_ACCENT_BG: Color = Color::Rgb(214, 168, 91);
const COLOR_STATUS_ACCENT_FG: Color = Color::Rgb(24, 24, 24);
const COLOR_LIST_ACTIVE_BG: Color = Color::Rgb(62, 64, 70);
const COLOR_LIST_ACTIVE_FG: Color = Color::Rgb(245, 244, 238);
const COLOR_LIST_INACTIVE_FG: Color = Color::Rgb(190, 176, 136);
const COLOR_TITLE_FG: Color = Color::Rgb(208, 196, 158);
const COLOR_SEPARATOR: Color = Color::Rgb(54, 56, 60);
const COLOR_PLACEHOLDER: Color = Color::Rgb(140, 140, 145);
const COLOR_MATCH_BG: Color = Color::Rgb(90, 78, 52);
const COLOR_MATCH_FG: Color = Color::Rgb(244, 236, 210);

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Library {
    artists: Vec<Artist>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artist {
    name: String,
    albums: Vec<Album>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Album {
    name: String,
    tracks: Vec<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    title: String,
    artist: String,
    album: String,
    track_number: Option<u32>,
    duration_seconds: Option<u64>,
    path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum ActivePane {
    Artists,
    Albums,
    Tracks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum LayoutMode {
    Full,
    TracksArt,
    ArtOnly,
}

#[derive(Debug, Clone)]
struct SearchMatch {
    pane: ActivePane,
    artist_index: usize,
    album_index: Option<usize>,
    track_index: Option<usize>,
}

struct LibraryLoad {
    receiver: mpsc::Receiver<io::Result<Library>>,
    started_at: Instant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedState {
    layout_mode: LayoutMode,
    active_pane: ActivePane,
    artist_index: usize,
    album_index: usize,
    track_index: usize,
}

pub struct App {
    library: Library,
    artist_index: usize,
    album_index: usize,
    track_index: usize,
    artist_scroll: usize,
    album_scroll: usize,
    track_scroll: usize,
    active_pane: ActivePane,
    layout_mode: LayoutMode,
    current_song: String,
    command_mode: bool,
    command_input: String,
    search_mode: bool,
    search_input: String,
    search_query: Option<String>,
    search_matches: Vec<SearchMatch>,
    search_match_index: usize,
    library_loading: Option<LibraryLoad>,
    status_message: Option<String>,
    clear_status_on_next_keypress: bool,
    queue: Vec<Track>,
    queue_index: usize,
    mpv: Option<MpvController>,
    volume_level: i64,
    volume_override: bool,
    paused: bool,
    playback_start: Option<Instant>,
    paused_at: Option<Instant>,
    paused_duration: Duration,
    art_picker: Picker,
    art_state: Option<StatefulProtocol>,
    art_source: Option<String>,
    art_cache: HashMap<String, Option<DynamicImage>>,
    art_loading: bool,
    art_deferred_path: Option<String>,
    art_defer_frames: u8,
    current_album_key: Option<String>,
    screen_width: u16,
    exit: bool,
}

impl App {
    pub fn new(library: Library, art_picker: Picker) -> Self {
        Self {
            library,
            artist_index: 0,
            album_index: 0,
            track_index: 0,
            artist_scroll: 0,
            album_scroll: 0,
            track_scroll: 0,
            active_pane: ActivePane::Artists,
            layout_mode: LayoutMode::Full,
            current_song: "Nothing playing".to_string(),
            command_mode: false,
            command_input: String::new(),
            search_mode: false,
            search_input: String::new(),
            search_query: None,
            search_matches: Vec::new(),
            search_match_index: 0,
            library_loading: None,
            status_message: None,
            clear_status_on_next_keypress: false,
            queue: Vec::new(),
            queue_index: 0,
            mpv: None,
            volume_level: 100,
            volume_override: false,
            paused: false,
            playback_start: None,
            paused_at: None,
            paused_duration: Duration::ZERO,
            art_picker,
            art_state: None,
            art_source: None,
            art_cache: HashMap::new(),
            art_loading: false,
            art_deferred_path: None,
            art_defer_frames: 0,
            current_album_key: None,
            screen_width: 0,
            exit: false,
        }
    }

    /// runs the application's main loop until the user quits
    pub fn run(&mut self, terminal: &mut DefaultTerminal) -> io::Result<()> {
        while !self.exit {
            terminal.draw(|frame| self.draw(frame))?;
            self.handle_events()?;
            self.tick();
        }
        Ok(())
    }

    /// updates the application's state based on user input
    fn handle_events(&mut self) -> io::Result<()> {
        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                // it's important to check that the event is a key press event as
                // crossterm also emits key release and repeat events on Windows.
                Event::Key(key_event) if key_event.kind == KeyEventKind::Press => {
                    self.handle_key_event(key_event)
                }
                _ => {}
            };
        }
        Ok(())
    }
    fn handle_key_event(&mut self, key_event: KeyEvent) {
        if self.library_loading.is_some() {
            if key_event.code == KeyCode::Char('q') {
                self.exit();
            }
            return;
        }
        if self.clear_status_on_next_keypress {
            self.status_message = None;
            self.clear_status_on_next_keypress = false;
        }
        if self.search_mode {
            self.handle_search_input(key_event);
            return;
        }
        if self.command_mode {
            self.handle_command_input(key_event);
            return;
        }
        match key_event.code {
            KeyCode::Char('q') => self.exit(),
            KeyCode::Tab => self.cycle_active_pane(1),
            KeyCode::BackTab => self.cycle_active_pane(-1),
            KeyCode::Up => self.adjust_volume(5),
            KeyCode::Down => self.adjust_volume(-5),
            KeyCode::Left => self.seek_relative(-10),
            KeyCode::Right => self.seek_relative(10),
            KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Char('j') => self.move_selection(1),
            KeyCode::Char('K') => self.move_selection(-10),
            KeyCode::Char('J') => self.move_selection(10),
            KeyCode::Char('n') => {
                if self.search_query.is_some() {
                    self.next_search_match(1);
                }
            }
            KeyCode::Char('N') => {
                if self.search_query.is_some() {
                    self.next_search_match(-1);
                }
            }
            KeyCode::Char('1') => self.set_layout_mode(LayoutMode::Full),
            KeyCode::Char('2') => self.set_layout_mode(LayoutMode::TracksArt),
            KeyCode::Char('3') => self.set_layout_mode(LayoutMode::ArtOnly),
            KeyCode::Char(']') => self.next_track(),
            KeyCode::Char('[') => self.prev_track(),
            KeyCode::Char('c') | KeyCode::Char(' ') => self.toggle_pause(),
            KeyCode::Char('s') => self.shuffle_artists(),
            KeyCode::Char('r') => self.reset_sorted_view(),
            KeyCode::Enter => self.handle_enter(),
            KeyCode::Char(':') => self.enter_command_mode(),
            KeyCode::Char('/') => self.enter_search_mode(),
            _ => {}
        }
    }
    fn exit(&mut self) {
        self.exit = true;
    }

    fn seek_relative(&mut self, seconds: i64) {
        if self.mpv.is_none() {
            return;
        }
        let value = seconds.to_string();
        if self.mpv_command(&["seek", &value, "relative"]).is_ok() {
            if let Some(start) = self.playback_start {
                let now = Instant::now();
                let delta = Duration::from_secs(seconds.unsigned_abs());
                let mut new_start = if seconds >= 0 {
                    start.checked_sub(delta).unwrap_or(start)
                } else {
                    start.checked_add(delta).unwrap_or(start)
                };
                if new_start > now {
                    new_start = now;
                }
                self.playback_start = Some(new_start);
                if let Some(paused_at) = self.paused_at {
                    let mut new_paused = if seconds >= 0 {
                        paused_at.checked_sub(delta).unwrap_or(paused_at)
                    } else {
                        paused_at.checked_add(delta).unwrap_or(paused_at)
                    };
                    if new_paused > now {
                        new_paused = now;
                    }
                    self.paused_at = Some(new_paused);
                }
            }
        }
    }

    fn adjust_volume(&mut self, delta: i64) {
        let next = self.volume_level.saturating_add(delta).clamp(0, 100);
        if next == self.volume_level {
            return;
        }
        let value = next.to_string();
        let mut applied = false;
        if self.mpv.is_some() {
            if self.mpv_command(&["set", "volume", &value]).is_ok() {
                applied = true;
            }
        } else {
            applied = true;
        }
        if applied {
            self.volume_level = next;
            self.volume_override = true;
        }
    }

    fn cycle_active_pane(&mut self, delta: i32) {
        if self.layout_mode != LayoutMode::Full {
            self.active_pane = ActivePane::Tracks;
            return;
        }
        let panes = [ActivePane::Artists, ActivePane::Albums, ActivePane::Tracks];
        let current = panes
            .iter()
            .position(|pane| *pane == self.active_pane)
            .unwrap_or(0);
        let mut next = current as i32 + delta;
        if next < 0 {
            next = panes.len() as i32 - 1;
        } else if next >= panes.len() as i32 {
            next = 0;
        }
        self.active_pane = panes[next as usize];
    }

    fn move_selection(&mut self, delta: i32) {
        match self.active_pane {
            ActivePane::Artists => {
                let len = self.library.artists.len();
                if len == 0 {
                    self.artist_index = 0;
                    self.album_index = 0;
                    self.track_index = 0;
                    self.artist_scroll = 0;
                    self.album_scroll = 0;
                    self.track_scroll = 0;
                    self.clear_album_art();
                    return;
                }
                self.artist_index = clamp_index(self.artist_index, len, delta);
                self.album_index = 0;
                self.track_index = 0;
                self.album_scroll = 0;
                self.track_scroll = 0;
            }
            ActivePane::Albums => {
                let len = self
                    .current_artist()
                    .map(|artist| artist.albums.len())
                    .unwrap_or(0);
                if len == 0 {
                    self.album_index = 0;
                    self.track_index = 0;
                    self.album_scroll = 0;
                    self.track_scroll = 0;
                    self.clear_album_art();
                    return;
                }
                self.album_index = clamp_index(self.album_index, len, delta);
                self.track_index = 0;
                self.track_scroll = 0;
            }
            ActivePane::Tracks => {
                let len = self
                    .current_album()
                    .map(|album| album.tracks.len())
                    .unwrap_or(0);
                if len == 0 {
                    self.track_index = 0;
                    self.track_scroll = 0;
                    self.clear_album_art();
                    return;
                }
                self.track_index = clamp_index(self.track_index, len, delta);
            }
        }
    }

    fn shuffle_artists(&mut self) {
        if self.library.artists.len() < 2 {
            self.status_message = Some("Not enough artists to shuffle.".to_string());
            self.clear_status_on_next_keypress = true;
            return;
        }

        self.library
            .artists
            .shuffle(&mut rand::thread_rng());
        self.artist_index = 0;
        self.album_index = 0;
        self.track_index = 0;
        self.artist_scroll = 0;
        self.album_scroll = 0;
        self.track_scroll = 0;

        if let Some(query) = self.search_query.clone() {
            self.update_search_results(&query);
        }

        self.status_message = Some("Artists shuffled.".to_string());
        self.clear_status_on_next_keypress = true;
    }

    fn reset_sorted_view(&mut self) {
        self.library
            .artists
            .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        for artist in &mut self.library.artists {
            artist
                .albums
                .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            for album in &mut artist.albums {
                album.tracks.sort_by(|a, b| {
                    let a_num = a.track_number.unwrap_or(u32::MAX);
                    let b_num = b.track_number.unwrap_or(u32::MAX);
                    a_num.cmp(&b_num).then_with(|| a.title.cmp(&b.title))
                });
            }
        }

        self.artist_index = 0;
        self.album_index = 0;
        self.track_index = 0;
        self.artist_scroll = 0;
        self.album_scroll = 0;
        self.track_scroll = 0;
        self.active_pane = if self.layout_mode == LayoutMode::Full {
            ActivePane::Artists
        } else {
            ActivePane::Tracks
        };
        self.clear_search_state();
        self.status_message = Some("View reset to default order.".to_string());
        self.clear_status_on_next_keypress = true;
    }

    fn handle_enter(&mut self) {
        match self.active_pane {
            ActivePane::Artists => {
                let Some(artist) = self.current_artist() else {
                    return;
                };
                self.queue = artist
                    .albums
                    .iter()
                    .flat_map(|album| album.tracks.clone())
                    .collect();
                self.queue_index = 0;
                self.start_queue();
            }
            ActivePane::Albums => {
                let Some(album) = self.current_album() else {
                    return;
                };
                self.queue = album.tracks.clone();
                self.queue_index = 0;
                self.start_queue();
            }
            ActivePane::Tracks => {
                let Some(album) = self.current_album() else {
                    return;
                };
                let start = self.track_index.min(album.tracks.len());
                self.queue = album.tracks[start..].to_vec();
                self.queue_index = 0;
                self.start_queue();
            }
        }
    }

    fn start_queue(&mut self) {
        if self.queue.is_empty() {
            self.current_song = "Nothing playing".to_string();
            self.stop_player();
            self.paused = false;
            self.playback_start = None;
            self.paused_at = None;
            self.paused_duration = Duration::ZERO;
            return;
        }
        if self.queue_index >= self.queue.len() {
            self.queue_index = 0;
        }
        let track = self.queue[self.queue_index].clone();
        if let Err(err) = self.play_track(&track) {
            self.status_message = Some(format!("Playback error: {}", err));
        }
    }

    fn play_track(&mut self, track: &Track) -> io::Result<()> {
        if !Path::new(&track.path).exists() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("track not found: {}", track.path),
            ));
        }
        self.ensure_mpv()?;
        self.mpv_command(&["loadfile", &track.path, "replace"])?;
        self.current_song = format!("{} - {}", track.title, track.artist);
        self.paused = false;
        self.playback_start = Some(Instant::now());
        self.paused_at = None;
        self.paused_duration = Duration::ZERO;
        let album_key = format!("{}|{}", track.artist, track.album);
        if !ENABLE_ARTWORK {
            self.clear_album_art();
            self.current_album_key = None;
        } else if self.current_album_key.as_deref() != Some(album_key.as_str()) {
            self.current_album_key = Some(album_key);
            self.art_loading = true;
            self.art_state = None;
            self.art_deferred_path = Some(track.path.clone());
            self.art_defer_frames = 1;
        }
        Ok(())
    }

    fn stop_player(&mut self) {
        if let Some(mut mpv) = self.mpv.take() {
            mpv.shutdown();
        }
        self.current_album_key = None;
        self.playback_start = None;
        self.paused_at = None;
        self.paused_duration = Duration::ZERO;
    }

    fn toggle_pause(&mut self) {
        if self.mpv.is_none() {
            return;
        };
        if self.mpv_command(&["cycle", "pause"]).is_ok() {
            if self.paused {
                if let Some(paused_at) = self.paused_at.take() {
                    self.paused_duration += paused_at.elapsed();
                }
                self.paused = false;
            } else {
                self.paused = true;
                self.paused_at = Some(Instant::now());
            }
        }
    }

    fn next_track(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        if self.queue_index + 1 >= self.queue.len() {
            self.queue.clear();
            self.queue_index = 0;
            self.current_song = "Nothing playing".to_string();
            self.stop_player();
            self.clear_album_art();
            return;
        }
        self.queue_index += 1;
        let track = self.queue[self.queue_index].clone();
        if let Err(err) = self.play_track(&track) {
            self.status_message = Some(format!("Playback error: {}", err));
        }
    }

    fn prev_track(&mut self) {
        if self.queue.is_empty() || self.queue_index == 0 {
            return;
        }
        self.queue_index -= 1;
        let track = self.queue[self.queue_index].clone();
        if let Err(err) = self.play_track(&track) {
            self.status_message = Some(format!("Playback error: {}", err));
        }
    }

    fn tick(&mut self) {
        self.process_deferred_art();
        self.poll_library_load();
        if self.paused {
            return;
        }
        if self.playback_start.is_none() {
            return;
        }
        if let Some(total) = self.current_track_duration() {
            if self.track_position() < total {
                return;
            }
            self.queue_index = self.queue_index.saturating_add(1);
            if self.queue_index < self.queue.len() {
                let track = self.queue[self.queue_index].clone();
                if let Err(err) = self.play_track(&track) {
                    self.status_message = Some(format!("Playback error: {}", err));
                }
            } else {
                self.current_song = "Nothing playing".to_string();
                self.playback_start = None;
                self.paused_at = None;
                self.paused_duration = Duration::ZERO;
                self.current_album_key = None;
            }
        }
    }

    fn process_deferred_art(&mut self) {
        if !ENABLE_ARTWORK {
            return;
        }
        if self.art_defer_frames > 0 {
            self.art_defer_frames = self.art_defer_frames.saturating_sub(1);
            return;
        }
        let Some(path) = self.art_deferred_path.take() else {
            return;
        };
        self.art_source = Some(path.clone());
        if let Some(cached) = self.art_cache.get(&path) {
            self.apply_album_art(cached.clone());
            self.art_loading = false;
            return;
        }
        let image = load_album_art_path(Path::new(&path));
        self.art_cache.insert(path, image.clone());
        self.apply_album_art(image);
        self.art_loading = false;
    }

    fn track_position(&self) -> Duration {
        let Some(start) = self.playback_start else {
            return Duration::ZERO;
        };
        let mut elapsed = start.elapsed().saturating_sub(self.paused_duration);
        if self.paused {
            if let Some(paused_at) = self.paused_at {
                elapsed = paused_at
                    .saturating_duration_since(start)
                    .saturating_sub(self.paused_duration);
            }
        }
        elapsed
    }

    fn current_track_duration(&self) -> Option<Duration> {
        self.queue
            .get(self.queue_index)
            .and_then(|track| track.duration_seconds)
            .map(Duration::from_secs)
    }

    fn clear_album_art(&mut self) {
        self.art_state = None;
        self.art_source = None;
        self.art_loading = false;
        self.art_deferred_path = None;
        self.art_defer_frames = 0;
    }

    fn apply_album_art(&mut self, image: Option<DynamicImage>) {
        match image {
            Some(image) => {
                self.art_state = Some(self.art_picker.new_resize_protocol(image));
            }
            None => self.clear_album_art(),
        }
    }

    fn render_album_art(&mut self, area: Rect, buf: &mut Buffer) {
        if !ENABLE_ARTWORK {
            return;
        }
        if area.height == 0 || area.width == 0 {
            return;
        }
        let title_area = Rect::new(area.x, area.y, area.width, 1);

        let body_area = Rect::new(
            area.x,
            area.y.saturating_add(1),
            area.width,
            area.height.saturating_sub(1),
        );
        let title = Line::from(Span::styled(
            " Album Art ",
            Style::new().add_modifier(Modifier::BOLD),
        ));
        Paragraph::new(title)
            .alignment(Alignment::Center)
            .render(title_area, buf);

        if body_area.height == 0 || body_area.width == 0 {
            return;
        }

        if let Some(state) = self.art_state.as_mut() {
            let box_area = centered_rect(
                body_area,
                Some(art_box_size(body_area, self.screen_width, self.layout_mode)),
            );
            let padded_area = box_area.inner(Margin {
                horizontal: ART_PADDING,
                vertical: ART_PADDING + 1,
            });
            if padded_area.width == 0 || padded_area.height == 0 {
                return;
            }
            let desired = state.size_for(Resize::Fit(None), padded_area);
            let render_area = centered_rect(padded_area, Some((desired.width, desired.height)));

            StatefulImage::default()
                .resize(Resize::Fit(None))
                // .resize(Resize::Crop(None))
                .render(render_area, buf, state);
        } else {
            let message = if self.art_loading {
                "Loading artwork..."
            } else {
                "No art"
            };
            Paragraph::new(Line::from(Span::styled(
                message,
                Style::new().fg(COLOR_PLACEHOLDER),
            )))
            .alignment(Alignment::Center)
            .render(body_area, buf);
        }
    }

    fn enter_command_mode(&mut self) {
        self.command_mode = true;
        self.search_mode = false;
        self.search_input.clear();
        self.command_input.clear();
        self.status_message = None;
    }

    fn exit_command_mode(&mut self) {
        self.command_mode = false;
        self.command_input.clear();
    }

    fn enter_search_mode(&mut self) {
        self.search_mode = true;
        self.search_input.clear();
        self.status_message = None;
    }

    fn exit_search_mode(&mut self) {
        self.search_mode = false;
        self.search_input.clear();
    }

    fn handle_search_input(&mut self, key_event: KeyEvent) {
        match key_event.code {
            KeyCode::Esc => self.exit_search_mode(),
            KeyCode::Enter => {
                let input = self.search_input.trim().to_string();
                self.exit_search_mode();
                if input.is_empty() {
                    self.clear_search();
                } else {
                    self.set_search_query(input);
                }
            }
            KeyCode::Backspace => {
                self.search_input.pop();
            }
            KeyCode::Char(ch) => {
                self.search_input.push(ch);
            }
            _ => {}
        }
    }

    fn handle_command_input(&mut self, key_event: KeyEvent) {
        match key_event.code {
            KeyCode::Esc => self.exit_command_mode(),
            KeyCode::Enter => {
                let input = self.command_input.trim().to_string();
                self.exit_command_mode();
                if !input.is_empty() {
                    if let Err(err) = self.execute_command(&input) {
                        self.status_message = Some(format!("Error: {}", err));
                    }
                }
            }
            KeyCode::Tab => self.autocomplete_command(),
            KeyCode::Backspace => {
                self.command_input.pop();
            }
            KeyCode::Char(ch) => {
                self.command_input.push(ch);
            }
            _ => {}
        }
    }

    fn execute_command(&mut self, input: &str) -> io::Result<()> {
        let mut parts = input.split_whitespace();
        let command = parts.next().unwrap_or("");
        match command {
            "add" => {
                let path_str = parts.collect::<Vec<_>>().join(" ");
                if path_str.is_empty() {
                    self.status_message = Some("Usage: add <path>".to_string());
                    return Ok(());
                }
                if self.library_loading.is_some() {
                    self.status_message = Some("Library add already in progress.".to_string());
                    return Ok(());
                }
                let path = PathBuf::from(path_str);
                self.start_library_load(path);
                Ok(())
            }
            "clear" => {
                let index_path = library_index_path();
                let _ = fs::remove_file(&index_path);
                self.library = Library::default();
                self.artist_index = 0;
                self.album_index = 0;
                self.track_index = 0;
                self.artist_scroll = 0;
                self.album_scroll = 0;
                self.track_scroll = 0;
                self.clear_album_art();
                self.clear_search_state();
                self.status_message = Some("Library cache cleared.".to_string());
                Ok(())
            }
            _ => {
                self.status_message = Some(format!("Unknown command: {}", command));
                Ok(())
            }
        }
    }

    fn start_library_load(&mut self, path: PathBuf) {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let result = load_library_from_path(&path);
            let _ = tx.send(result);
        });
        self.library_loading = Some(LibraryLoad {
            receiver: rx,
            started_at: Instant::now(),
        });
        self.status_message = None;
    }

    fn poll_library_load(&mut self) {
        let result = match self.library_loading.as_ref() {
            Some(load) => load.receiver.try_recv(),
            None => return,
        };
        match result {
            Ok(result) => {
                self.library_loading = None;
                match result {
                    Ok(library) => self.apply_loaded_library(library),
                    Err(err) => {
                        self.status_message = Some(format!("Error: {}", err));
                    }
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.library_loading = None;
                self.status_message = Some("Error: library load canceled.".to_string());
            }
        }
    }

    fn apply_loaded_library(&mut self, library: Library) {
        self.library = library;
        self.artist_index = 0;
        self.album_index = 0;
        self.track_index = 0;
        self.artist_scroll = 0;
        self.album_scroll = 0;
        self.track_scroll = 0;
        self.clear_search_state();
        self.status_message = Some("Library updated.".to_string());
    }

    fn autocomplete_command(&mut self) {
        let input = self.command_input.clone();
        let Some(path_str) = input.strip_prefix("add ") else {
            return;
        };
        if let Some(completed) = autocomplete_path(path_str) {
            self.command_input = format!("add {}", completed);
        }
    }

    fn current_artist(&self) -> Option<&Artist> {
        self.library.artists.get(self.artist_index)
    }

    fn current_album(&self) -> Option<&Album> {
        self.current_artist()
            .and_then(|artist| artist.albums.get(self.album_index))
    }

    fn set_layout_mode(&mut self, mode: LayoutMode) {
        self.layout_mode = mode;
        if mode != LayoutMode::Full {
            self.active_pane = ActivePane::Tracks;
        }
    }

    fn clear_search_state(&mut self) {
        self.search_mode = false;
        self.search_input.clear();
        self.search_query = None;
        self.search_matches.clear();
        self.search_match_index = 0;
    }

    fn clear_search(&mut self) {
        self.search_query = None;
        self.search_matches.clear();
        self.search_match_index = 0;
    }

    fn set_search_query(&mut self, query: String) {
        let query = query.trim().to_string();
        self.search_query = Some(query.clone());
        self.update_search_results(&query);
        if self.search_matches.is_empty() {
            self.status_message = Some(format!("No matches for /{query}"));
        } else {
            self.status_message = None;
            self.apply_search_match(0);
        }
    }

    fn update_search_results(&mut self, query: &str) {
        let query = query.to_lowercase();
        self.search_matches.clear();
        self.search_match_index = 0;
        if query.is_empty() {
            return;
        }
        for (artist_index, artist) in self.library.artists.iter().enumerate() {
            if artist.name.to_lowercase().contains(&query) {
                self.search_matches.push(SearchMatch {
                    pane: ActivePane::Artists,
                    artist_index,
                    album_index: None,
                    track_index: None,
                });
            }
            for (album_index, album) in artist.albums.iter().enumerate() {
                if album.name.to_lowercase().contains(&query) {
                    self.search_matches.push(SearchMatch {
                        pane: ActivePane::Albums,
                        artist_index,
                        album_index: Some(album_index),
                        track_index: None,
                    });
                }
                for (track_index, track) in album.tracks.iter().enumerate() {
                    if track.title.to_lowercase().contains(&query) {
                        self.search_matches.push(SearchMatch {
                            pane: ActivePane::Tracks,
                            artist_index,
                            album_index: Some(album_index),
                            track_index: Some(track_index),
                        });
                    }
                }
            }
        }
    }

    fn apply_search_match(&mut self, index: usize) {
        let Some(entry) = self.search_matches.get(index) else {
            return;
        };
        self.artist_index = entry.artist_index;
        match entry.pane {
            ActivePane::Artists => {
                self.album_index = 0;
                self.track_index = 0;
                self.album_scroll = 0;
                self.track_scroll = 0;
            }
            ActivePane::Albums => {
                self.album_index = entry.album_index.unwrap_or(0);
                self.track_index = 0;
                self.track_scroll = 0;
            }
            ActivePane::Tracks => {
                if let Some(album_index) = entry.album_index {
                    self.album_index = album_index;
                }
                if let Some(track_index) = entry.track_index {
                    self.track_index = track_index;
                }
            }
        }
        self.active_pane = entry.pane;
        if self.layout_mode != LayoutMode::Full {
            self.active_pane = ActivePane::Tracks;
        }
    }

    fn next_search_match(&mut self, delta: i32) {
        if self.search_matches.is_empty() {
            return;
        }
        let len = self.search_matches.len() as i32;
        let mut index = self.search_match_index as i32 + delta;
        index = ((index % len) + len) % len;
        self.search_match_index = index as usize;
        self.apply_search_match(self.search_match_index);
    }

    fn persisted_state(&self) -> PersistedState {
        PersistedState {
            layout_mode: self.layout_mode,
            active_pane: self.active_pane,
            artist_index: self.artist_index,
            album_index: self.album_index,
            track_index: self.track_index,
        }
    }

    fn apply_persisted_state(&mut self, state: PersistedState) {
        self.layout_mode = state.layout_mode;

        let artist_len = self.library.artists.len();
        self.artist_index = state.artist_index.min(artist_len.saturating_sub(1));

        let album_len = self
            .library
            .artists
            .get(self.artist_index)
            .map(|artist| artist.albums.len())
            .unwrap_or(0);
        self.album_index = state.album_index.min(album_len.saturating_sub(1));

        let track_len = self
            .library
            .artists
            .get(self.artist_index)
            .and_then(|artist| artist.albums.get(self.album_index))
            .map(|album| album.tracks.len())
            .unwrap_or(0);
        self.track_index = state.track_index.min(track_len.saturating_sub(1));

        self.active_pane = if self.layout_mode == LayoutMode::Full {
            state.active_pane
        } else {
            ActivePane::Tracks
        };
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = save_ui_state(&self.persisted_state());
        self.stop_player();
    }
}

fn mpv_socket_path() -> PathBuf {
    let pid = std::process::id();
    PathBuf::from(format!("/tmp/russy-mpv-{pid}.sock"))
}

fn mpv_binary() -> String {
    std::env::var("MPV_BIN").unwrap_or_else(|_| "mpv".to_string())
}

fn mpv_use_config() -> bool {
    matches!(std::env::var("RUSSY_MPV_USE_CONFIG"), Ok(val) if val == "1")
}

fn connect_mpv_socket(path: &Path) -> io::Result<std::os::unix::net::UnixStream> {
    std::os::unix::net::UnixStream::connect(path)
}

fn connect_mpv_socket_retry(
    path: &Path,
    attempts: usize,
    delay: Duration,
) -> io::Result<std::os::unix::net::UnixStream> {
    let mut last_err = None;
    for _ in 0..attempts {
        match connect_mpv_socket(path) {
            Ok(stream) => return Ok(stream),
            Err(err) => last_err = Some(err),
        }
        sleep(delay);
    }
    Err(last_err.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("mpv socket missing at {}", path.display()),
        )
    }))
}

struct MpvController {
    child: Child,
    socket_path: PathBuf,
    next_request_id: u64,
}

impl MpvController {
    fn spawn() -> io::Result<Self> {
        let socket_path = mpv_socket_path();
        let _ = fs::remove_file(&socket_path);
        let mpv_bin = mpv_binary();
        let mut command = std::process::Command::new(&mpv_bin);
        command.args([
            "--idle=yes",
            "--no-terminal",
            "--force-window=no",
            "--audio-display=no",
        ]);
        if !mpv_use_config() {
            command.arg("--no-config");
        }
        command.arg(format!("--input-ipc-server={}", socket_path.display()));
        let mut child = command
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|err| {
                if err.kind() == io::ErrorKind::NotFound {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("mpv binary not found (set MPV_BIN or update PATH): {mpv_bin}"),
                    )
                } else {
                    err
                }
            })?;

        let connect_result = connect_mpv_socket_retry(&socket_path, 80, Duration::from_millis(25));
        if let Err(err) = &connect_result {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(io::Error::new(
                    io::ErrorKind::Other,
                    format!("mpv exited early with status {status}: {err}"),
                ));
            }
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!(
                    "mpv IPC socket not ready at {}: {err}",
                    socket_path.display()
                ),
            ));
        }
        drop(connect_result);

        Ok(Self {
            child,
            socket_path,
            next_request_id: 1,
        })
    }

    fn request(&mut self, command: Value) -> io::Result<Value> {
        if let Ok(Some(status)) = self.child.try_wait() {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("mpv exited with status {status}"),
            ));
        }
        let mut stream =
            connect_mpv_socket_retry(&self.socket_path, 10, Duration::from_millis(25))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let request_id = self.next_request_id;
        self.next_request_id += 1;
        let mut payload = match command {
            Value::Object(mut map) => {
                map.insert("request_id".to_string(), Value::Number(request_id.into()));
                Value::Object(map)
            }
            _ => serde_json::json!({
                "command": command,
                "request_id": request_id
            }),
        };
        if !payload.get("command").is_some() {
            payload = serde_json::json!({
                "command": payload,
                "request_id": request_id
            });
        }
        let payload = serde_json::to_string(&payload)
            .map_err(|err| io::Error::new(io::ErrorKind::Other, err))?;
        stream.write_all(payload.as_bytes())?;
        stream.write_all(b"\n")?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        loop {
            line.clear();
            let bytes = reader.read_line(&mut line)?;
            if bytes == 0 {
                break;
            }
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let Some(id) = value.get("request_id").and_then(|val| val.as_u64()) else {
                continue;
            };
            if id != request_id {
                continue;
            }
            return Ok(value);
        }
        Err(io::Error::new(io::ErrorKind::Other, "mpv response missing"))
    }

    fn send_command(&mut self, command: &[&str]) -> io::Result<()> {
        let response = self.request(serde_json::json!({ "command": command }))?;
        let error = response
            .get("error")
            .and_then(|val| val.as_str())
            .unwrap_or("unknown error");
        if error == "success" {
            return Ok(());
        }
        Err(io::Error::new(
            io::ErrorKind::Other,
            format!("mpv error: {error}"),
        ))
    }

    fn get_property_f64(&mut self, name: &str) -> io::Result<f64> {
        let response = self.request(serde_json::json!({
            "command": ["get_property", name]
        }))?;
        let error = response
            .get("error")
            .and_then(|val| val.as_str())
            .unwrap_or("unknown error");
        if error != "success" {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("mpv error: {error}"),
            ));
        }
        response
            .get("data")
            .and_then(|val| val.as_f64())
            .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "mpv response missing data"))
    }

    fn shutdown(&mut self) {
        let _ = self.send_command(&["quit"]);
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            if let Ok(Some(_)) = self.child.try_wait() {
                let _ = fs::remove_file(&self.socket_path);
                return;
            }
            sleep(Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.socket_path);
    }
}

impl App {
    fn ensure_mpv(&mut self) -> io::Result<()> {
        if self.mpv.is_none() {
            let mut mpv = MpvController::spawn()?;
            if self.volume_override {
                let value = self.volume_level.to_string();
                let _ = mpv.send_command(&["set", "volume", &value]);
            } else if let Ok(volume) = mpv.get_property_f64("volume") {
                self.volume_level = volume.round().clamp(0.0, 100.0) as i64;
            }
            self.mpv = Some(mpv);
        }
        Ok(())
    }

    fn mpv_command(&mut self, command: &[&str]) -> io::Result<()> {
        self.ensure_mpv()?;
        match self.mpv.as_mut() {
            Some(mpv) => mpv.send_command(command),
            None => Err(io::Error::new(io::ErrorKind::Other, "mpv unavailable")),
        }
    }
}

impl Widget for &mut App {
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.screen_width = area.width;
        if let Some(load) = &self.library_loading {
            Clear.render(area, buf);
            let center_x = area.x + (area.width / 2);
            let center_y = area.y + (area.height / 2);
            let spinner = loading_spinner(load.started_at);
            let message = format!("[{spinner}] Adding music library, please wait");
            let style = Style::new()
                .fg(COLOR_TITLE_FG)
                .add_modifier(Modifier::BOLD);
            draw_centered_text(buf, area, center_y, center_x, &message, style);
            return;
        }
        let area = area.inner(Margin {
            horizontal: 1,
            vertical: 0,
        });

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(0), Constraint::Length(1)])
            .split(area);
        let main_area = chunks[0];
        let status_area = chunks[1];

        let search_active = self
            .search_query
            .as_ref()
            .map(|query| !query.is_empty())
            .unwrap_or(false);
        let mut artist_matches = HashSet::new();
        let mut album_matches = HashSet::new();
        let mut track_matches = HashSet::new();
        if search_active {
            for entry in &self.search_matches {
                match entry.pane {
                    ActivePane::Artists => {
                        artist_matches.insert(entry.artist_index);
                    }
                    ActivePane::Albums => {
                        if entry.artist_index == self.artist_index {
                            if let Some(album_index) = entry.album_index {
                                album_matches.insert(album_index);
                            }
                        }
                    }
                    ActivePane::Tracks => {
                        if entry.artist_index == self.artist_index {
                            if let Some(album_index) = entry.album_index {
                                if album_index == self.album_index {
                                    if let Some(track_index) = entry.track_index {
                                        track_matches.insert(track_index);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        match self.layout_mode {
            LayoutMode::Full => {
                let rows = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Percentage(50),
                        Constraint::Length(1),
                        Constraint::Percentage(50),
                    ])
                    .split(main_area);
                let top_row = Layout::default()
                    .direction(Direction::Horizontal)
                    .constraints([
                        Constraint::Percentage(50),
                        Constraint::Length(1),
                        Constraint::Percentage(50),
                    ])
                    .split(rows[0]);
                let bottom_row = Layout::default()
                    .direction(Direction::Horizontal)
                    .constraints([
                        Constraint::Percentage(50),
                        Constraint::Length(1),
                        Constraint::Percentage(50),
                    ])
                    .split(rows[2]);

                let artists_area = top_row[0];
                let albums_area = top_row[2];
                let tracks_area = bottom_row[0];
                let art_area = bottom_row[2];
                let v_sep_top = top_row[1];
                let v_sep_bottom = bottom_row[1];
                let h_sep = rows[1];

                draw_separators(buf, v_sep_top, v_sep_bottom, h_sep);

                let artists_height = artists_area.height as usize;
                let albums_height = albums_area.height as usize;
                let tracks_height = tracks_area.height as usize;
                let artists_list_height = artists_height.saturating_sub(1);
                let albums_list_height = albums_height.saturating_sub(1);
                let tracks_list_height = tracks_height.saturating_sub(1);

                let artist_names: Vec<String> = self
                    .library
                    .artists
                    .iter()
                    .map(|artist| artist.name.clone())
                    .collect();
                let album_names: Vec<String> = self
                    .current_artist()
                    .map(|artist| artist.albums.iter().map(|a| a.name.clone()).collect())
                    .unwrap_or_default();
                let track_names: Vec<String> = self
                    .current_album()
                    .map(|album| album.tracks.iter().map(track_display_name).collect())
                    .unwrap_or_default();

                self.artist_scroll = ensure_visible(
                    artist_names.len(),
                    self.artist_index,
                    self.artist_scroll,
                    artists_list_height,
                );
                self.album_scroll = ensure_visible(
                    album_names.len(),
                    self.album_index,
                    self.album_scroll,
                    albums_list_height,
                );
                self.track_scroll = ensure_visible(
                    track_names.len(),
                    self.track_index,
                    self.track_scroll,
                    tracks_list_height,
                );

                let artist_lines = list_lines(
                    &artist_names,
                    selected_index(self.library.artists.len(), self.artist_index),
                    self.active_pane == ActivePane::Artists,
                    if search_active {
                        Some(&artist_matches)
                    } else {
                        None
                    },
                    "No artists",
                    self.artist_scroll,
                    artists_list_height,
                );
                let album_lines = list_lines(
                    &album_names,
                    selected_index(album_names.len(), self.album_index),
                    self.active_pane == ActivePane::Albums,
                    if search_active {
                        Some(&album_matches)
                    } else {
                        None
                    },
                    "No albums",
                    self.album_scroll,
                    albums_list_height,
                );
                let track_lines = list_lines(
                    &track_names,
                    selected_index(track_names.len(), self.track_index),
                    self.active_pane == ActivePane::Tracks,
                    if search_active {
                        Some(&track_matches)
                    } else {
                        None
                    },
                    "No tracks",
                    self.track_scroll,
                    tracks_list_height,
                );

                let artist_lines = with_title(artist_lines, "Artists", artists_height);
                let album_lines = with_title(album_lines, "Albums", albums_height);
                let track_lines = with_title(track_lines, "Tracks", tracks_height);

                Paragraph::new(artist_lines).render(artists_area, buf);
                Paragraph::new(album_lines).render(albums_area, buf);
                Paragraph::new(track_lines).render(tracks_area, buf);
                self.render_album_art(art_area, buf);
            }
            LayoutMode::TracksArt => {
                let columns = Layout::default()
                    .direction(Direction::Horizontal)
                    .constraints([
                        Constraint::Percentage(50),
                        Constraint::Length(1),
                        Constraint::Percentage(50),
                    ])
                    .split(main_area);
                let tracks_area = columns[0];
                let art_area = columns[2];
                let v_sep = columns[1];
                draw_vertical_separator(buf, v_sep);

                let tracks_height = tracks_area.height as usize;
                let tracks_list_height = tracks_height.saturating_sub(1);
                let track_names: Vec<String> = self
                    .current_album()
                    .map(|album| album.tracks.iter().map(track_display_name).collect())
                    .unwrap_or_default();

                self.track_scroll = ensure_visible(
                    track_names.len(),
                    self.track_index,
                    self.track_scroll,
                    tracks_list_height,
                );
                let track_lines = list_lines(
                    &track_names,
                    selected_index(track_names.len(), self.track_index),
                    true,
                    if search_active {
                        Some(&track_matches)
                    } else {
                        None
                    },
                    "No tracks",
                    self.track_scroll,
                    tracks_list_height,
                );
                let track_lines = with_title(track_lines, "Tracks", tracks_height);
                Paragraph::new(track_lines).render(tracks_area, buf);
                self.render_album_art(art_area, buf);
            }
            LayoutMode::ArtOnly => {
                self.render_album_art(main_area, buf);
            }
        }

        let status = if self.command_mode {
            Line::from(vec![
                Span::styled(
                    " CMD ",
                    Style::new()
                        .fg(COLOR_STATUS_ACCENT_BG)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(format!(":{}_", self.command_input)),
            ])
        } else if self.search_mode {
            Line::from(Span::raw(format!("/{input}_", input = self.search_input)))
        } else if let Some(message) = &self.status_message {
            Line::from(Span::styled(
                format!(" {} ", message),
                Style::new().fg(COLOR_STATUS_ACCENT_BG),
            ))
        } else {
            let label = format!(" {}", self.current_song);
            let elapsed = format_time(self.track_position());
            let total = format_time_option(self.current_track_duration());
            let timer_text = format!("{elapsed}/{total}");
            let timer_block = format!(" [{timer_text}] ");
            let volume_block = format!(" [VOL {}%] ", self.volume_level);
            let mut left_block = format!("{timer_block}{label}");
            if let Some(query) = self.search_query.as_ref() {
                if !query.is_empty() {
                    let total = self.search_matches.len();
                    let current = if total == 0 {
                        0
                    } else {
                        self.search_match_index.saturating_add(1)
                    };
                    let search_block = format!(" [/{query} {current}/{total}] ");
                    left_block.push_str(&search_block);
                }
            }
            let status_width = status_area.width as usize;
            let volume_width = display_width(&volume_block);
            let max_left = status_width.saturating_sub(volume_width);
            let left_block = truncate_to_width(&left_block, max_left);
            let left_width = display_width(&left_block);
            let padding = status_width
                .saturating_sub(left_width)
                .saturating_sub(volume_width);
            let filler = " ".repeat(padding);
            let accent_style = Style::new()
                .bg(COLOR_STATUS_ACCENT_BG)
                .fg(COLOR_STATUS_ACCENT_FG)
                .add_modifier(Modifier::BOLD);
            Line::from(vec![
                Span::raw(left_block),
                Span::raw(filler),
                Span::styled(volume_block, accent_style),
            ])
        };
        Paragraph::new(status)
            .style(Style::new().bg(COLOR_STATUS_BG).fg(COLOR_STATUS_FG))
            .render(status_area, buf);
    }
}

impl App {
    fn draw(&mut self, frame: &mut Frame) {
        frame.render_widget(self, frame.area());
    }
}

fn main() -> io::Result<()> {
    let library_root = library_root();
    let library = load_library(&library_root)?;
    let mut picker = Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks());
    let is_alacritty = std::env::var("TERM")
        .map(|term| term.to_ascii_lowercase().contains("alacritty"))
        .unwrap_or(false);
    if is_alacritty || picker.protocol_type() != ProtocolType::Kitty {
        picker.set_protocol_type(ProtocolType::Halfblocks);
    }
    let mut app = App::new(library, picker);
    if let Some(state) = load_ui_state() {
        app.apply_persisted_state(state);
    }
    ratatui::run(|terminal| app.run(terminal))
}

fn library_root() -> PathBuf {
    let music_lib = PathBuf::from("music_lib");
    if music_lib.exists() {
        return music_lib;
    }
    PathBuf::from("music_library")
}

fn library_index_path() -> PathBuf {
    if let Some(home) = env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".config")
            .join("russy")
            .join(INDEX_FILE);
    }
    PathBuf::from(".config").join("russy").join(INDEX_FILE)
}

fn ui_state_path() -> PathBuf {
    if let Some(home) = env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".config")
            .join("russy")
            .join(UI_STATE_FILE);
    }
    PathBuf::from(".config").join("russy").join(UI_STATE_FILE)
}

fn load_library(root: &Path) -> io::Result<Library> {
    let index_path = library_index_path();
    if let Ok(bytes) = fs::read(&index_path) {
        if let Ok(library) = bincode::deserialize::<Library>(&bytes) {
            return Ok(library);
        }
    }

    let library = scan_library(root)?;
    let bytes =
        bincode::serialize(&library).map_err(|err| io::Error::new(io::ErrorKind::Other, err))?;
    if let Some(parent) = index_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&index_path, bytes)?;
    Ok(library)
}

fn load_ui_state() -> Option<PersistedState> {
    let bytes = fs::read(ui_state_path()).ok()?;
    serde_json::from_slice::<PersistedState>(&bytes).ok()
}

fn save_ui_state(state: &PersistedState) -> io::Result<()> {
    let bytes =
        serde_json::to_vec(state).map_err(|err| io::Error::new(io::ErrorKind::Other, err))?;
    let path = ui_state_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes)
}

fn load_library_from_path(root: &Path) -> io::Result<Library> {
    let index_path = library_index_path();
    let _ = fs::remove_file(&index_path);
    let library = scan_library(root)?;
    let bytes =
        bincode::serialize(&library).map_err(|err| io::Error::new(io::ErrorKind::Other, err))?;
    if let Some(parent) = index_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&index_path, bytes)?;
    Ok(library)
}

fn scan_library(root: &Path) -> io::Result<Library> {
    let mut artists: BTreeMap<String, BTreeMap<String, Vec<Track>>> = BTreeMap::new();

    for entry in WalkDir::new(root).into_iter().filter_map(Result::ok) {
        let path = entry.path();
        if !entry.file_type().is_file() {
            continue;
        }
        if !is_supported_audio(path) {
            continue;
        }
        let canonical_path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());

        let fallback_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown Title")
            .to_string();
        let (folder_artist, folder_album) = artist_album_from_path(path);

        let mut track = Track {
            title: fallback_title,
            artist: folder_artist
                .clone()
                .unwrap_or_else(|| "Unknown Artist".to_string()),
            album: folder_album
                .clone()
                .unwrap_or_else(|| "Unknown Album".to_string()),
            track_number: None,
            duration_seconds: None,
            path: canonical_path.to_string_lossy().to_string(),
        };

        if let Ok(tagged_file) = Probe::open(&canonical_path).and_then(|probe| probe.read()) {
            if let Some(tag) = tagged_file
                .primary_tag()
                .or_else(|| tagged_file.first_tag())
            {
                if let Some(title) = tag.title() {
                    track.title = title.to_string();
                }
                if let Some(artist) = tag.artist() {
                    track.artist = artist.to_string();
                }
                if let Some(album) = tag.album() {
                    track.album = album.to_string();
                }
                track.track_number = tag.track();
            }
            let duration = tagged_file.properties().duration().as_secs();
            if duration > 0 {
                track.duration_seconds = Some(duration);
            }
        }

        let artist_name = track.artist.clone();
        let album_name = track.album.clone();
        artists
            .entry(artist_name)
            .or_default()
            .entry(album_name)
            .or_default()
            .push(track);
    }

    let artists = artists
        .into_iter()
        .map(|(artist_name, albums)| {
            let albums = albums
                .into_iter()
                .map(|(album_name, mut tracks)| {
                    tracks.sort_by(|a, b| {
                        let a_num = a.track_number.unwrap_or(u32::MAX);
                        let b_num = b.track_number.unwrap_or(u32::MAX);
                        a_num.cmp(&b_num).then_with(|| a.title.cmp(&b.title))
                    });
                    Album {
                        name: album_name,
                        tracks,
                    }
                })
                .collect();
            Artist {
                name: artist_name,
                albums,
            }
        })
        .collect();

    Ok(Library { artists })
}

fn is_supported_audio(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("mp3")
            | Some("flac")
            | Some("wav")
            | Some("m4a")
            | Some("aac")
            | Some("ogg")
            | Some("opus")
            | Some("wma")
            | Some("aiff")
            | Some("alac")
    )
}

fn artist_album_from_path(path: &Path) -> (Option<String>, Option<String>) {
    let album = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(|s| s.to_string());
    let artist = path
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(|s| s.to_string());
    (artist, album)
}

fn clamp_index(current: usize, len: usize, delta: i32) -> usize {
    if len == 0 {
        return 0;
    }
    let mut next = current as i32 + delta;
    if next < 0 {
        next = 0;
    } else if next >= len as i32 {
        next = len as i32 - 1;
    }
    next as usize
}

fn ensure_visible(len: usize, selected: usize, scroll: usize, height: usize) -> usize {
    if len == 0 || height == 0 {
        return 0;
    }
    let mut next_scroll = scroll.min(len.saturating_sub(1));
    if selected < next_scroll {
        next_scroll = selected;
    } else if selected >= next_scroll + height {
        next_scroll = selected + 1 - height;
    }
    let max_scroll = len.saturating_sub(height);
    next_scroll.min(max_scroll)
}

fn format_time(duration: Duration) -> String {
    let total_secs = duration.as_secs();
    let minutes = total_secs / 60;
    let seconds = total_secs % 60;
    format!("{minutes:02}:{seconds:02}")
}

fn format_time_option(duration: Option<Duration>) -> String {
    match duration {
        Some(value) => format_time(value),
        None => "--:--".to_string(),
    }
}

fn autocomplete_path(input: &str) -> Option<String> {
    let expanded = expand_tilde(input);
    let sep = std::path::MAIN_SEPARATOR;
    let is_dir_input = expanded.ends_with(sep) || expanded.is_empty();
    let input_path = PathBuf::from(&expanded);

    let (dir, prefix) = if is_dir_input {
        (input_path, String::new())
    } else if let Some(parent) = input_path.parent() {
        let prefix = input_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_string();
        (parent.to_path_buf(), prefix)
    } else {
        (PathBuf::from("."), expanded)
    };

    let read_dir = fs::read_dir(&dir).ok()?;
    let mut matches: Vec<(String, bool)> = Vec::new();
    for entry in read_dir.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with(&prefix) {
            continue;
        }
        let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
        matches.push((name, is_dir));
    }
    if matches.is_empty() {
        return None;
    }

    matches.sort_by(|a, b| a.0.cmp(&b.0));
    let completed = if matches.len() == 1 {
        let (name, is_dir) = &matches[0];
        let mut completed = join_path(&dir, name);
        if *is_dir {
            completed.push(sep);
        }
        completed
    } else {
        let names: Vec<String> = matches.iter().map(|(name, _)| name.clone()).collect();
        let common = common_prefix(&names);
        if common.len() <= prefix.len() {
            return None;
        }
        join_path(&dir, &common)
    };

    let display = if dir == PathBuf::from(".") {
        completed.trim_start_matches(&format!(".{sep}")).to_string()
    } else {
        completed
    };
    Some(display)
}

fn expand_tilde(input: &str) -> String {
    if let Some(stripped) = input.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{}/{}", home, stripped);
        }
    }
    input.to_string()
}

fn common_prefix(items: &[String]) -> String {
    let mut iter = items.iter();
    let Some(first) = iter.next() else {
        return String::new();
    };
    let mut prefix = first.clone();
    for item in iter {
        while !item.starts_with(&prefix) && !prefix.is_empty() {
            prefix.pop();
        }
        if prefix.is_empty() {
            break;
        }
    }
    prefix
}

fn join_path(dir: &Path, name: &str) -> String {
    if dir.as_os_str().is_empty() {
        return name.to_string();
    }
    dir.join(name).to_string_lossy().to_string()
}

fn selected_index(len: usize, index: usize) -> Option<usize> {
    if len == 0 {
        None
    } else {
        Some(index.min(len - 1))
    }
}

fn track_display_name(track: &Track) -> String {
    match track.track_number {
        Some(number) => format!("{number:02} {}", track.title),
        None => track.title.clone(),
    }
}

fn list_lines<'a>(
    items: &'a [String],
    selected: Option<usize>,
    active: bool,
    match_indices: Option<&HashSet<usize>>,
    empty_label: &'a str,
    scroll: usize,
    height: usize,
) -> Vec<Line<'a>> {
    if items.is_empty() {
        return vec![Line::from(empty_label)];
    }

    items
        .iter()
        .skip(scroll)
        .take(height.max(1))
        .enumerate()
        .map(|(index, item)| {
            let absolute_index = index + scroll;
            let style = match selected {
                Some(selected_index) if selected_index == absolute_index && active => Style::new()
                    .bg(COLOR_LIST_ACTIVE_BG)
                    .fg(COLOR_LIST_ACTIVE_FG)
                    .add_modifier(Modifier::BOLD),
                Some(selected_index) if selected_index == absolute_index => Style::new()
                    .fg(COLOR_LIST_INACTIVE_FG)
                    .add_modifier(Modifier::BOLD),
                _ => {
                    if match_indices
                        .map(|indices| indices.contains(&absolute_index))
                        .unwrap_or(false)
                    {
                        Style::new()
                            .bg(COLOR_MATCH_BG)
                            .fg(COLOR_MATCH_FG)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::new()
                    }
                }
            };
            Line::from(Span::styled(item.as_str(), style))
        })
        .collect()
}

fn with_title<'a>(mut lines: Vec<Line<'a>>, title: &'a str, height: usize) -> Vec<Line<'a>> {
    if height == 0 {
        return Vec::new();
    }
    let title_line = Line::from(Span::styled(
        format!(" {} ", title),
        Style::new().fg(COLOR_TITLE_FG).add_modifier(Modifier::BOLD),
    ));
    let mut out = Vec::with_capacity(lines.len() + 1);
    out.push(title_line);
    out.append(&mut lines);
    out.truncate(height);
    out
}

fn draw_separators(buf: &mut Buffer, v_top: Rect, v_bottom: Rect, h_sep: Rect) {
    let vertical = "│";
    let horizontal = "─";
    let intersection = "┼";

    for y in v_top.y..v_top.y.saturating_add(v_top.height) {
        if let Some(cell) = buf.cell_mut((v_top.x, y)) {
            cell.set_symbol(vertical);
            cell.set_style(Style::new().fg(COLOR_SEPARATOR));
        }
    }
    for y in v_bottom.y..v_bottom.y.saturating_add(v_bottom.height) {
        if let Some(cell) = buf.cell_mut((v_bottom.x, y)) {
            cell.set_symbol(vertical);
            cell.set_style(Style::new().fg(COLOR_SEPARATOR));
        }
    }
    for x in h_sep.x..h_sep.x.saturating_add(h_sep.width) {
        if let Some(cell) = buf.cell_mut((x, h_sep.y)) {
            cell.set_symbol(horizontal);
            cell.set_style(Style::new().fg(COLOR_SEPARATOR));
        }
    }

    if h_sep.x <= v_top.x && v_top.x < h_sep.x + h_sep.width {
        if let Some(cell) = buf.cell_mut((v_top.x, h_sep.y)) {
            cell.set_symbol(intersection);
            cell.set_style(Style::new().fg(COLOR_SEPARATOR));
        }
    }
}

fn draw_vertical_separator(buf: &mut Buffer, v_sep: Rect) {
    let vertical = "│";
    for y in v_sep.y..v_sep.y.saturating_add(v_sep.height) {
        if let Some(cell) = buf.cell_mut((v_sep.x, y)) {
            cell.set_symbol(vertical);
            cell.set_style(Style::new().fg(COLOR_SEPARATOR));
        }
    }
}

fn draw_centered_text(
    buf: &mut Buffer,
    area: Rect,
    y: u16,
    center_x: u16,
    text: &str,
    style: Style,
) {
    if y < area.y || y >= area.y.saturating_add(area.height) {
        return;
    }
    let text_width = text.chars().count() as i32;
    let start_x = (center_x as i32) - (text_width / 2);
    for (offset, ch) in text.chars().enumerate() {
        let draw_x = start_x + offset as i32;
        if draw_x < area.x as i32 {
            continue;
        }
        let draw_x = draw_x as u16;
        if draw_x >= area.x.saturating_add(area.width) {
            break;
        }
        if let Some(cell) = buf.cell_mut((draw_x, y)) {
            cell.set_symbol(&ch.to_string());
            cell.set_style(style);
        }
    }
}

fn loading_spinner(started_at: Instant) -> char {
    const FRAMES: [char; 4] = ['|', '/', '-', '\\'];
    let frame = (started_at.elapsed().as_millis() / 150) as usize;
    FRAMES[frame % FRAMES.len()]
}

fn centered_rect(area: Rect, desired: Option<(u16, u16)>) -> Rect {
    let Some((desired_width, desired_height)) = desired else {
        return area;
    };
    let width = desired_width.min(area.width);
    let height = desired_height.min(area.height);
    let x = area.x + (area.width.saturating_sub(width) / 2);
    let y = area.y + (area.height.saturating_sub(height) / 2);
    Rect::new(x, y, width, height)
}

fn truncate_to_width(input: &str, max_width: usize) -> String {
    if display_width(input) <= max_width {
        return input.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let take = max_width.saturating_sub(1);
    let mut out = String::with_capacity(max_width);
    let mut width = 0;
    for ch in input.chars() {
        let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + ch_width > take {
            break;
        }
        out.push(ch);
        width += ch_width;
    }
    out.push('…');
    out
}

fn display_width(input: &str) -> usize {
    UnicodeWidthStr::width(input)
}

fn art_box_size(area: Rect, screen_width: u16, layout_mode: LayoutMode) -> (u16, u16) {
    let max_w = area.width.max(1);
    let max_h = area.height.max(1);
    let target_w = match layout_mode {
        LayoutMode::Full => (screen_width / 3).max(1).min(max_w),
        LayoutMode::TracksArt => max_w,
        LayoutMode::ArtOnly => max_w,
    };
    let target_h = (target_w / 2).max(1).min(max_h);
    (target_w, target_h)
}

fn load_album_art_path(path: &Path) -> Option<DynamicImage> {
    load_embedded_art_path(path).or_else(|| load_folder_art_path(path))
}

fn load_embedded_art_path(path: &Path) -> Option<DynamicImage> {
    let tagged_file = Probe::open(path).and_then(|probe| probe.read()).ok()?;
    let tag = tagged_file
        .primary_tag()
        .or_else(|| tagged_file.first_tag())?;
    let picture = tag
        .get_picture_type(PictureType::CoverFront)
        .or_else(|| tag.pictures().first())?;
    image::load_from_memory(picture.data()).ok()
}

fn load_folder_art_path(path: &Path) -> Option<DynamicImage> {
    let folder = path.parent()?;
    if let Some(image) = load_folder_art_fast(folder) {
        return Some(image);
    }
    let mut best: Option<(u64, DynamicImage)> = None;
    let entries = fs::read_dir(folder).ok()?;
    for entry in entries.filter_map(Result::ok) {
        let entry_path = entry.path();
        if !is_supported_image(&entry_path) {
            continue;
        }
        if let Ok(image) = image::open(&entry_path) {
            let (w, h) = image.dimensions();
            let score = u64::from(w) * u64::from(h);
            match &best {
                Some((best_score, _)) if *best_score >= score => {}
                _ => best = Some((score, image)),
            }
        }
    }
    best.map(|(_, image)| image)
}

fn load_folder_art_fast(folder: &Path) -> Option<DynamicImage> {
    let candidates = ["cover", "folder", "album", "front", "artwork", "art"];
    let exts = ["jpg", "jpeg", "png", "webp", "gif", "bmp"];
    for name in candidates {
        for ext in exts {
            let candidate = folder.join(format!("{name}.{ext}"));
            if candidate.is_file() {
                if let Ok(image) = image::open(&candidate) {
                    return Some(image);
                }
            }
        }
    }
    None
}

fn is_supported_image(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("jpg") | Some("jpeg") | Some("png") | Some("gif") | Some("webp") | Some("bmp")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render() {
        let mut app = App::new(Library::default(), Picker::halfblocks());
        let mut buf = Buffer::empty(Rect::new(0, 0, 50, 10));

        (&mut app).render(buf.area, &mut buf);

        let status_line: String = (0..buf.area.width)
            .map(|x| buf[(x, buf.area.height - 1)].symbol())
            .collect();
        assert!(status_line.contains("Nothing playing"));
    }
    #[test]
    fn handle_key_event() {
        let mut app = App::new(Library::default(), Picker::halfblocks());
        app.handle_key_event(KeyCode::Char('q').into());
        assert!(app.exit);
    }

    #[test]
    fn reshuffle_status_clears_on_next_keypress() {
        let library = build_library_for_search();
        let mut app = App::new(library, Picker::halfblocks());

        app.handle_key_event(KeyCode::Char('s').into());
        assert_eq!(app.status_message.as_deref(), Some("Artists shuffled."));

        app.handle_key_event(KeyCode::Char('j').into());
        assert!(app.status_message.is_none());
    }

    fn build_library_for_search() -> Library {
        let track = |title: &str, artist: &str, album: &str| Track {
            title: title.to_string(),
            artist: artist.to_string(),
            album: album.to_string(),
            track_number: None,
            duration_seconds: None,
            path: format!("/tmp/{artist}-{album}-{title}.mp3"),
        };

        Library {
            artists: vec![
                Artist {
                    name: "Andromeda".to_string(),
                    albums: vec![Album {
                        name: "An Album".to_string(),
                        tracks: vec![track("Another Track", "Andromeda", "An Album")],
                    }],
                },
                Artist {
                    name: "Banshee".to_string(),
                    albums: vec![Album {
                        name: "Bandits".to_string(),
                        tracks: vec![track("Sands", "Banshee", "Bandits")],
                    }],
                },
            ],
        }
    }

    #[test]
    fn search_collects_matches_in_order() {
        let library = build_library_for_search();
        let mut app = App::new(library, Picker::halfblocks());

        app.update_search_results("an");

        let panes: Vec<ActivePane> = app.search_matches.iter().map(|m| m.pane).collect();
        assert_eq!(
            panes,
            vec![
                ActivePane::Artists,
                ActivePane::Albums,
                ActivePane::Tracks,
                ActivePane::Artists,
                ActivePane::Albums,
                ActivePane::Tracks
            ]
        );
    }

    #[test]
    fn search_wraps_with_navigate() {
        let library = build_library_for_search();
        let mut app = App::new(library, Picker::halfblocks());

        app.set_search_query("an".to_string());
        let last = app.search_matches.len().saturating_sub(1);
        app.next_search_match(-1);
        assert_eq!(app.search_match_index, last);
    }

    #[test]
    fn reset_sorted_view_restores_order_and_position() {
        let library = build_library_for_search();
        let mut app = App::new(library, Picker::halfblocks());

        app.library.artists.swap(0, 1);
        app.artist_index = 1;
        app.album_index = 1;
        app.track_index = 1;
        app.artist_scroll = 1;
        app.album_scroll = 1;
        app.track_scroll = 1;
        app.active_pane = ActivePane::Albums;
        app.search_query = Some("an".to_string());
        app.search_matches = vec![SearchMatch {
            pane: ActivePane::Artists,
            artist_index: 0,
            album_index: None,
            track_index: None,
        }];

        app.reset_sorted_view();

        assert_eq!(app.library.artists[0].name, "Andromeda");
        assert_eq!(app.artist_index, 0);
        assert_eq!(app.album_index, 0);
        assert_eq!(app.track_index, 0);
        assert_eq!(app.artist_scroll, 0);
        assert_eq!(app.album_scroll, 0);
        assert_eq!(app.track_scroll, 0);
        assert_eq!(app.active_pane, ActivePane::Artists);
        assert!(app.search_query.is_none());
        assert!(app.search_matches.is_empty());
    }
}
