//! Sounds for incoming messages, played through rodio on a thread of their own.
//!
//! The files are `sounds/<name>.<format>` next to the executable, e.g. `sounds/private.ogg`:
//! names are `public`, `private` and `highlight`; formats are WAV, Ogg Vorbis, FLAC and MP3.
//! A sound without a file isn't played. Which sound a message gets is decided by [`sound_for`].

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use rodio::{Decoder, DeviceSinkBuilder, Source};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    /// A channel message in a tab that would speak it.
    Public,
    /// Any message in a private conversation.
    Private,
    /// A channel message that mentions us.
    Highlight,
}

impl Sound {
    /// The file name, without the extension.
    fn name(self) -> &'static str {
        match self {
            Sound::Public => "public",
            Sound::Private => "private",
            Sound::Highlight => "highlight",
        }
    }
}

const SOUNDS: [Sound; 3] = [Sound::Public, Sound::Private, Sound::Highlight];

/// Tried in this order when more than one file has the sound's name.
const EXTENSIONS: [&str; 4] = ["wav", "ogg", "flac", "mp3"];

/// A burst of messages (a paste, a busy channel) plays a sound once rather than stacking it.
const COOLDOWN: Duration = Duration::from_millis(300);

/// The sound for someone else's message: a private message always gets the private sound, a
/// mention always gets the highlight sound, and a channel message gets the public sound only
/// when it would be spoken (`speaks`: all speech and the tab's speech are on).
pub fn sound_for(private: bool, speaks: bool, mentions_me: bool) -> Option<Sound> {
    if private {
        Some(Sound::Private)
    } else if mentions_me {
        Some(Sound::Highlight)
    } else if speaks {
        Some(Sound::Public)
    } else {
        None
    }
}

pub struct Sounds {
    /// None when there are no sound files or the audio device couldn't be opened.
    sender: Option<Sender<Sound>>,
    /// Percent, read by the audio thread for each sound it starts.
    volume: Arc<AtomicU8>,
    /// Problems loading the files or opening the audio device, to show the user.
    pub errors: Vec<String>,
}

impl Sounds {
    /// Loads the files in `sounds` next to the executable, to play at `volume` percent.
    pub fn new(volume: u8) -> Self {
        let sounds = match std::env::current_exe() {
            Ok(exe) => Self::from_dir(&exe.with_file_name("sounds")),
            Err(e) => Self {
                sender: None,
                volume: Arc::default(),
                errors: vec![format!("Sounds aren't available: {e}")],
            },
        };
        sounds.set_volume(volume);
        sounds
    }

    /// Reads and checks each sound's file in `dir`, then starts the audio thread if any loaded.
    pub fn from_dir(dir: &Path) -> Self {
        let mut errors = Vec::new();
        let mut loaded: [Option<Arc<[u8]>>; 3] = Default::default();
        for (slot, sound) in loaded.iter_mut().zip(SOUNDS) {
            let Some(path) = find(dir, sound) else {
                continue;
            };
            match load(&path) {
                Ok(bytes) => *slot = Some(bytes),
                Err(e) => errors.push(format!("Couldn't load sound {}: {e}", path.display())),
            }
        }
        let mut sounds = Self {
            sender: None,
            volume: Arc::new(AtomicU8::new(100)),
            errors,
        };
        if loaded.iter().any(Option::is_some) {
            match start(loaded, sounds.volume.clone()) {
                Ok(sender) => sounds.sender = Some(sender),
                Err(e) => sounds.errors.push(format!("Sounds aren't available: {e}")),
            }
        }
        sounds
    }

    /// Percent; applies to sounds started from now on.
    pub fn set_volume(&self, volume: u8) {
        self.volume.store(volume.min(100), Ordering::Relaxed);
    }

    /// Starts playing `sound` without waiting for it. Sounds without a file are skipped.
    pub fn play(&self, sound: Sound) {
        if std::env::var_os("IRCTEST_SPEECH_LOG").is_some() {
            println!("SOUND: {sound:?}");
            return;
        }
        if let Some(sender) = &self.sender {
            let _ = sender.send(sound);
        }
    }
}

/// The first file in `dir` with the sound's name and a supported extension.
fn find(dir: &Path, sound: Sound) -> Option<PathBuf> {
    EXTENSIONS
        .iter()
        .map(|ext| dir.join(format!("{}.{ext}", sound.name())))
        .find(|path| path.is_file())
}

/// Reads a sound into memory and makes sure rodio can decode it, so a bad file is reported
/// once at startup rather than failing silently on every message.
fn load(path: &Path) -> Result<Arc<[u8]>, String> {
    let bytes: Arc<[u8]> = std::fs::read(path).map_err(|e| e.to_string())?.into();
    Decoder::new(Cursor::new(bytes.clone())).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Opens the default audio device on a new thread that plays sounds as they're sent. The
/// device is opened before returning so a failure can be reported.
fn start(loaded: [Option<Arc<[u8]>>; 3], volume: Arc<AtomicU8>) -> Result<Sender<Sound>, String> {
    let (sender, receiver) = mpsc::channel();
    let (opened, result) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("sound".into())
        .spawn(move || {
            let mut sink = match DeviceSinkBuilder::open_default_sink() {
                Ok(sink) => sink,
                Err(e) => {
                    let _ = opened.send(Err(e.to_string()));
                    return;
                }
            };
            sink.log_on_drop(false);
            let _ = opened.send(Ok(()));
            play_until_closed(&sink, &loaded, &volume, &receiver);
        })
        .map_err(|e| e.to_string())?;
    result
        .recv()
        .map_err(|_| "the sound thread stopped".to_string())??;
    Ok(sender)
}

/// Plays each sound sent until every sender is dropped.
fn play_until_closed(
    sink: &rodio::MixerDeviceSink,
    loaded: &[Option<Arc<[u8]>>; 3],
    volume: &AtomicU8,
    receiver: &Receiver<Sound>,
) {
    let mut last_played: [Option<Instant>; 3] = [None; 3];
    for sound in receiver {
        let i = SOUNDS.iter().position(|&s| s == sound).unwrap_or_default();
        let Some(bytes) = &loaded[i] else { continue };
        let volume = volume.load(Ordering::Relaxed);
        if volume == 0 {
            continue;
        }
        if last_played[i].is_some_and(|at| at.elapsed() < COOLDOWN) {
            continue;
        }
        last_played[i] = Some(Instant::now());
        // Checked when loaded, so this only fails if the format is something odd.
        if let Ok(decoder) = Decoder::new(Cursor::new(bytes.clone())) {
            // Scaled to how loud it sounds rather than linearly, like a system volume control.
            sink.mixer()
                .add(decoder.amplify_normalized(f32::from(volume) / 100.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("irctest-sound-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sound_rules() {
        assert_eq!(sound_for(false, true, false), Some(Sound::Public));
        assert_eq!(
            sound_for(false, false, false),
            None,
            "channel that wouldn't speak"
        );
        assert_eq!(
            sound_for(true, false, false),
            Some(Sound::Private),
            "private always plays"
        );
        assert_eq!(
            sound_for(false, false, true),
            Some(Sound::Highlight),
            "highlight always plays"
        );
        assert_eq!(
            sound_for(true, true, true),
            Some(Sound::Private),
            "private beats highlight"
        );
    }

    #[test]
    fn files_are_found_by_name_and_extension() {
        let dir = TempDir::new("find");
        std::fs::write(dir.0.join("private.ogg"), b"").unwrap();
        std::fs::write(dir.0.join("highlight.mp3"), b"").unwrap();
        std::fs::write(dir.0.join("highlight.wav"), b"").unwrap();
        assert_eq!(find(&dir.0, Sound::Public), None);
        assert_eq!(
            find(&dir.0, Sound::Private),
            Some(dir.0.join("private.ogg"))
        );
        assert_eq!(
            find(&dir.0, Sound::Highlight),
            Some(dir.0.join("highlight.wav")),
            "wav is preferred"
        );
    }

    #[test]
    fn undecodable_file_is_reported() {
        let dir = TempDir::new("bad");
        std::fs::write(dir.0.join("public.wav"), b"not a sound").unwrap();
        let sounds = Sounds::from_dir(&dir.0);
        assert!(sounds.sender.is_none());
        assert_eq!(sounds.errors.len(), 1);
        assert!(sounds.errors[0].contains("public.wav"));
    }

    #[test]
    fn no_files_starts_nothing() {
        let sounds = Sounds::from_dir(Path::new("no-such-directory"));
        assert!(sounds.sender.is_none());
        assert!(sounds.errors.is_empty());
    }
}
