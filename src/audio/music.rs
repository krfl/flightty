use rand::Rng;
use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink};
use std::io::BufReader;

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

pub struct SoundManager {
    _stream: OutputStream,
    _handle: OutputStreamHandle,
    music_sink: Sink,
    playing: bool,
    start_index: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Track {
    #[allow(dead_code)]
    None,
    Menu,
    Flight,
}

impl SoundManager {
    pub fn new() -> Option<Self> {
        let (stream, handle) = OutputStream::try_default().ok()?;
        let sink = Sink::try_new(&handle).ok()?;
        sink.set_volume(0.3);
        let start_index = rand::rng().random_range(0..TRACKS.len());
        Some(Self {
            _stream: stream,
            _handle: handle,
            music_sink: sink,
            playing: false,
            start_index,
        })
    }

    pub fn play(&mut self, _track: Track) {
        if self.playing && !self.music_sink.empty() {
            return;
        }

        if !self.playing {
            self.music_sink.stop();
            self.music_sink = Sink::try_new(&self._handle).unwrap();
            self.music_sink.set_volume(0.3);

            // Queue every track to play in turn, then repeat
            self.append_playlist();
            self.music_sink.play();
            self.playing = true;
        }

        // If sink is empty, the playlist finished. Restart it.
        if self.music_sink.empty() {
            self.append_playlist();
        }
    }

    fn append_playlist(&self) {
        // Play all tracks starting from the random start index, wrapping around
        for i in 0..TRACKS.len() {
            let idx = (self.start_index + i) % TRACKS.len();
            let cursor = std::io::Cursor::new(TRACKS[idx]);
            let reader = BufReader::new(cursor);
            if let Ok(source) = Decoder::new(reader) {
                self.music_sink.append(source);
            }
        }
    }

    pub fn stop(&mut self) {
        self.music_sink.stop();
        self.music_sink = Sink::try_new(&self._handle).unwrap();
        self.playing = false;
    }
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
