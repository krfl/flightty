use rand::Rng;
use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink};
use std::io::BufReader;
use std::time::Duration;

/// The soundtrack, Ogg Vorbis encoded from the masters by
/// scripts/encode-music.sh.
const TRACKS: [&[u8]; 6] = [
    include_bytes!("../../assets/music/01.ogg"),
    include_bytes!("../../assets/music/02.ogg"),
    include_bytes!("../../assets/music/03.ogg"),
    include_bytes!("../../assets/music/04.ogg"),
    include_bytes!("../../assets/music/05.ogg"),
    include_bytes!("../../assets/music/06.ogg"),
];

/// How far into a track "previous" goes back to the start of it instead of
/// to the track before, like most music players.
const RESTART_AFTER: Duration = Duration::from_secs(3);

pub struct SoundManager {
    _stream: OutputStream,
    handle: OutputStreamHandle,
    sink: Sink,
    /// Index into `TRACKS` of the track playing, or the one to start next.
    current: usize,
    playing: bool,
    /// Set when a track starts, until the caller takes it to show its name.
    /// The first track of a run starts quietly.
    just_started: Option<usize>,
    started_any: bool,
}

impl SoundManager {
    pub fn new() -> Option<Self> {
        let (stream, handle) = OutputStream::try_default().ok()?;
        let sink = Sink::try_new(&handle).ok()?;
        Some(Self {
            _stream: stream,
            handle,
            sink,
            current: rand::rng().random_range(0..TRACKS.len()),
            playing: false,
            just_started: None,
            started_any: false,
        })
    }

    /// Keep the music going. Call once a frame while it should be playing:
    /// it starts the current track if nothing is playing, picks up where it
    /// was after a pause and moves on to the next one when a track ends.
    pub fn play(&mut self) {
        if !self.playing {
            self.start();
        } else if self.sink.is_paused() {
            self.sink.play();
        } else if self.sink.empty() {
            self.current = (self.current + 1) % TRACKS.len();
            self.start();
        }
    }

    /// Skip to the next track.
    pub fn next(&mut self) {
        self.current = (self.current + 1) % TRACKS.len();
        self.start();
    }

    /// Go back to the start of this track, or to the track before if this
    /// one has only just begun.
    pub fn previous(&mut self) {
        // How far the track has played, so time spent paused doesn't count.
        if !self.playing || self.sink.get_pos() < RESTART_AFTER {
            self.current = (self.current + TRACKS.len() - 1) % TRACKS.len();
        }
        self.start();
    }

    /// Hold the music where it is. `play` carries on from there.
    pub fn pause(&mut self) {
        self.sink.pause();
    }

    /// The number of a track that has just started, counting from 1, once.
    pub fn take_started(&mut self) -> Option<usize> {
        self.just_started.take()
    }

    fn start(&mut self) {
        // A fresh sink drops whatever was queued, so a skip cuts over at once.
        self.sink.stop();
        if let Ok(sink) = Sink::try_new(&self.handle) {
            self.sink = sink;
        }
        self.sink.set_volume(0.3);
        let cursor = std::io::Cursor::new(TRACKS[self.current]);
        if let Ok(source) = Decoder::new(BufReader::new(cursor)) {
            self.sink.append(source);
        }
        self.sink.play();
        self.playing = true;
        if self.started_any {
            self.just_started = Some(self.current + 1);
        }
        self.started_any = true;
    }
}

/// Where the music on or off setting is kept between runs.
const MUTE_FILE: &str = "music.conf";

/// Whether the music was turned off last time.
pub fn load_muted() -> bool {
    let Some(dir) = crate::input::gamepad::config_path() else { return false };
    std::fs::read_to_string(dir.join(MUTE_FILE)).is_ok_and(|s| s.trim() == "off")
}

pub fn save_muted(muted: bool) {
    let Some(dir) = crate::input::gamepad::config_path() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(MUTE_FILE), if muted { "off" } else { "on" });
}

#[cfg(test)]
mod tests {
    use super::TRACKS;
    use rodio::{Decoder, Source};
    use std::io::{BufReader, Cursor};

    #[test]
    fn every_track_decodes_to_sound() {
        for (i, bytes) in TRACKS.iter().enumerate() {
            let source = Decoder::new(BufReader::new(Cursor::new(*bytes)))
                .unwrap_or_else(|e| panic!("track {} won't decode: {e}", i + 1));
            assert_eq!(source.channels(), 2, "track {}", i + 1);
            assert_eq!(source.sample_rate(), 48_000, "track {}", i + 1);
            // The first few seconds hold real sound, not just silence.
            let loudest = source.take(48_000 * 2 * 5).map(|s| s.unsigned_abs()).max().unwrap_or(0);
            assert!(loudest > 1000, "track {} is silent at the start", i + 1);
        }
    }
}
