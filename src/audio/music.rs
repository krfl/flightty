use rand::Rng;
use rodio::cpal::traits::HostTrait;
use rodio::{Decoder, DeviceTrait, OutputStream, OutputStreamHandle, Sink, Source};
use std::io::BufReader;
use std::time::{Duration, Instant};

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

/// How often to look at which output device the system plays on.
const CHECK_DEVICE_EVERY: Duration = Duration::from_secs(2);
/// How long a playing track can stand still before the device it plays on
/// counts as gone.
const STALLED_AFTER: Duration = Duration::from_secs(2);

pub struct SoundManager {
    _stream: OutputStream,
    handle: OutputStreamHandle,
    sink: Sink,
    /// The name of the output device the stream plays on, if it has one.
    device: Option<String>,
    check_device_at: Instant,
    /// Where the track was when the sink was made, since a sink counts from
    /// zero and a track picked up on a new device starts partway in.
    offset: Duration,
    /// The play position last seen and when it last moved.
    last_pos: Duration,
    moved_at: Instant,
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
        let (stream, handle, sink, device) = open()?;
        let now = Instant::now();
        Some(Self {
            _stream: stream,
            handle,
            sink,
            device,
            check_device_at: now + CHECK_DEVICE_EVERY,
            offset: Duration::ZERO,
            last_pos: Duration::ZERO,
            moved_at: now,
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
        self.follow_device();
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
        if !self.playing || self.position() < RESTART_AFTER {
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
        self.load(Duration::ZERO);
        self.playing = true;
        if self.started_any {
            self.just_started = Some(self.current + 1);
        }
        self.started_any = true;
    }

    /// Put the current track on a fresh sink, `at` into it.
    fn load(&mut self, at: Duration) {
        // A fresh sink drops whatever was queued, so a skip cuts over at once.
        self.sink.stop();
        if let Ok(sink) = Sink::try_new(&self.handle) {
            self.sink = sink;
        }
        self.sink.set_volume(0.3);
        let cursor = std::io::Cursor::new(TRACKS[self.current]);
        if let Ok(source) = Decoder::new(BufReader::new(cursor)) {
            self.sink.append(SkipLater { inner: source, skip: Some(at) });
        }
        self.sink.play();
        self.offset = at;
        self.last_pos = Duration::ZERO;
        self.moved_at = Instant::now();
    }

    /// How far into the current track it is.
    fn position(&self) -> Duration {
        self.offset + self.sink.get_pos()
    }

    /// Move to another output device when the one playing goes away, or
    /// when the system switches to a new one, like headphones plugged in.
    /// The track carries on from where it was. A switch is spotted by the
    /// device's name. That never changes on Linux, so there only a device
    /// going away is noticed.
    fn follow_device(&mut self) {
        let now = Instant::now();
        // A stream whose device went away stops taking sound, so the track
        // stands still.
        let pos = self.sink.get_pos();
        if pos != self.last_pos || !self.playing || self.sink.is_paused() || self.sink.empty() {
            self.last_pos = pos;
            self.moved_at = now;
        }
        let stalled = now - self.moved_at > STALLED_AFTER;
        let switched = now >= self.check_device_at && {
            self.check_device_at = now + CHECK_DEVICE_EVERY;
            default_device_name() != self.device
        };
        if !stalled && !switched {
            return;
        }
        let Some((stream, handle, sink, device)) = open() else {
            // Nothing to play on yet. Look again in a while.
            self.moved_at = now;
            return;
        };
        let at = self.position();
        self.sink = sink;
        self._stream = stream;
        self.handle = handle;
        self.device = device;
        if self.playing {
            self.load(at);
        }
    }
}

/// A track that starts partway in. The Ogg decoder can't seek, so getting
/// there means decoding everything before it, up to about 0.3 s near the
/// end of a track. That waits until the audio thread first asks for sound,
/// so the game doesn't stop for it.
struct SkipLater<S> {
    inner: S,
    skip: Option<Duration>,
}

impl<S: Source<Item = i16>> Iterator for SkipLater<S> {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        if let Some(at) = self.skip.take() {
            let frames = (at.as_secs_f64() * f64::from(self.inner.sample_rate())) as u64;
            for _ in 0..frames * u64::from(self.inner.channels()) {
                self.inner.next()?;
            }
        }
        self.inner.next()
    }
}

impl<S: Source<Item = i16>> Source for SkipLater<S> {
    fn current_frame_len(&self) -> Option<usize> {
        // Unknown until the skip is done.
        if self.skip.is_some() { None } else { self.inner.current_frame_len() }
    }

    fn channels(&self) -> u16 {
        self.inner.channels()
    }

    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// An output stream on the system's output device, a sink on it and the
/// device's name.
fn open() -> Option<(OutputStream, OutputStreamHandle, Sink, Option<String>)> {
    let device = rodio::cpal::default_host().default_output_device();
    let (stream, handle) = match &device {
        Some(d) => OutputStream::try_from_device(d).or_else(|_| OutputStream::try_default()),
        None => OutputStream::try_default(),
    }
    .ok()?;
    let sink = Sink::try_new(&handle).ok()?;
    Some((stream, handle, sink, device.and_then(|d| d.name().ok())))
}

fn default_device_name() -> Option<String> {
    rodio::cpal::default_host().default_output_device().and_then(|d| d.name().ok())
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
    use super::{SkipLater, TRACKS};
    use rodio::{Decoder, Source};
    use std::io::{BufReader, Cursor};
    use std::time::Duration;

    #[test]
    fn a_late_start_lands_where_skipping_by_hand_does() {
        let decode = || Decoder::new(BufReader::new(Cursor::new(TRACKS[0]))).unwrap();
        let late: Vec<i16> = SkipLater { inner: decode(), skip: Some(Duration::from_secs(10)) }.take(4800).collect();
        let by_hand: Vec<i16> = decode().skip(48_000 * 2 * 10).take(4800).collect();
        assert_eq!(late, by_hand);
        assert!(late.iter().any(|&s| s != 0));
    }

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
