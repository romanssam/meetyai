use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hound::{SampleFormat, WavSpec, WavWriter};
use meetyai::device::Source;
use meetyai::knowledge::KnowledgeBase;

use super::{Config, source_id};

mod cleanup;
pub(crate) mod handles;
pub(crate) mod transcripts;

pub(crate) use cleanup::{Cleanup, cleanup};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn base() -> Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .ok_or("Не найдена папка LOCALAPPDATA")?;
    Ok(PathBuf::from(local).join("meetyai").join("recordings"))
}

fn valid_session(directory: &str) -> bool {
    directory
        .strip_prefix("capture-")
        .and_then(|name| name.split_once('-'))
        .is_some_and(|(ns, pid)| ns.parse::<u128>().is_ok() && pid.parse::<u32>().is_ok())
}

pub(super) fn create_directory(config: &Config) -> Result<Option<Directory>> {
    if !config.save_audio && !config.save_transcript {
        return Ok(None);
    }
    let owner = match &config.meeting_key {
        Some(key) => Some((super::meetings::database()?, key.clone())),
        None => None,
    };
    Ok(Some(Directory::create(&base()?, owner)?))
}

pub(super) struct Directory {
    pub(super) path: PathBuf,
    handle: File,
    owner: Option<Owner>,
}

struct Owner {
    db: KnowledgeBase,
    meeting: String,
    name: String,
    identity: Vec<u8>,
}

fn created_identity(file: &File) -> Result<Vec<u8>> {
    Ok(handles::identity(file).inspect_err(|_| {
        let _ = handles::remove(file);
    })?)
}

impl Directory {
    fn create(base: &Path, owner: Option<(KnowledgeBase, String)>) -> Result<Self> {
        let root = handles::Root::open(base, true)?;
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let kind = if owner.is_some() {
            "capture"
        } else {
            "offline"
        };
        let name = format!("{kind}-{nanos}-{}", std::process::id());
        let handle = root.directory(&name, handles::Operation::Create)?;
        let path = base.join(&name);
        let owner = if let Some((db, meeting)) = owner {
            let identity = created_identity(&handle)?;
            if db.register_recording(&meeting, &name, &identity).is_err() {
                let _ = handles::remove(&handle);
                return Err("Не удалось привязать папку записи к встрече.".into());
            }
            Some(Owner {
                db,
                meeting,
                name,
                identity,
            })
        } else {
            None
        };
        Ok(Self {
            path,
            handle,
            owner,
        })
    }

    fn file(&self, name: &str) -> Result<BufWriter<File>> {
        let file = handles::track(&self.handle, name, handles::Operation::Create)?;
        if let Some(owner) = &self.owner
            && owner
                .db
                .register_recording_file(
                    &owner.meeting,
                    &owner.name,
                    &owner.identity,
                    name,
                    &created_identity(&file)?,
                )
                .is_err()
        {
            let _ = handles::remove(&file);
            return Err("Не удалось привязать файл записи к встрече.".into());
        }
        Ok(BufWriter::new(file))
    }
}

#[derive(Default)]
pub(super) struct TrackArchive {
    audio: Option<WavWriter<BufWriter<File>>>,
    transcript: Option<BufWriter<File>>,
}

impl TrackArchive {
    pub(super) fn open(
        dir: &Directory,
        source: Source,
        rate: u32,
        channels: usize,
        audio: bool,
        transcript: bool,
    ) -> Result<Self> {
        let name = source_id(source);
        let wav = if audio {
            let spec = WavSpec {
                channels: channels.try_into()?,
                sample_rate: rate,
                bits_per_sample: 16,
                sample_format: SampleFormat::Int,
            };
            Some(WavWriter::new(dir.file(&format!("{name}.wav"))?, spec)?)
        } else {
            None
        };
        let text = if transcript {
            Some(dir.file(&format!("{name}.txt"))?)
        } else {
            None
        };
        Ok(Self {
            audio: wav,
            transcript: text,
        })
    }

    pub(super) fn has_transcript(&self) -> bool {
        self.transcript.is_some()
    }

    pub(super) fn write_line(&mut self, text: &str) -> Result<()> {
        if let Some(file) = &mut self.transcript {
            writeln!(file, "{text}")?;
            file.flush()?;
        }
        Ok(())
    }

    pub(super) fn write_audio(&mut self, at: Duration, samples: &[f32]) -> Result<()> {
        let Some(wav) = &mut self.audio else {
            return Ok(());
        };
        Self::fill_silence(wav, at)?;
        for value in samples {
            wav.write_sample((value.clamp(-1., 1.) * i16::MAX as f32).round() as i16)?;
        }
        Ok(())
    }

    fn fill_silence(wav: &mut WavWriter<BufWriter<File>>, at: Duration) -> Result<()> {
        let spec = wav.spec();
        let frame = (at.as_nanos() * u128::from(spec.sample_rate) / 1_000_000_000) as u64;
        let missing = frame.saturating_sub(u64::from(wav.duration()));
        if missing > u64::from(spec.sample_rate) / 500 {
            for _ in 0..missing * u64::from(spec.channels) {
                wav.write_sample(0_i16)?;
            }
        }
        Ok(())
    }

    pub(super) fn finish(mut self, at: Duration) -> Result<()> {
        if let Some(wav) = &mut self.audio {
            Self::fill_silence(wav, at)?;
        }
        self.close()
    }

    pub(super) fn close(self) -> Result<()> {
        if let Some(wav) = self.audio {
            wav.finalize()?;
        }
        if let Some(mut file) = self.transcript {
            file.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn audio_and_transcript_have_independent_outputs() {
        let base = tempfile::tempdir().unwrap();
        let dir = Directory::create(base.path(), None).unwrap();
        let mut system = TrackArchive::open(&dir, Source::System, 8_000, 1, true, false).unwrap();
        system
            .write_audio(Duration::from_millis(10), &[0.5; 80])
            .unwrap();
        system.write_line("Приватная расшифровка").unwrap();
        system.finish(Duration::from_millis(20)).unwrap();
        assert!(!dir.path.join("system.txt").exists());
        assert_eq!(
            hound::WavReader::open(dir.path.join("system.wav"))
                .unwrap()
                .duration(),
            160
        );
        let mut mic = TrackArchive::open(&dir, Source::Microphone, 48_000, 2, false, true).unwrap();
        mic.write_audio(Duration::ZERO, &[0.5; 96]).unwrap();
        mic.write_line("Проверка").unwrap();
        mic.finish(Duration::from_millis(1)).unwrap();
        assert!(!dir.path.join("microphone.wav").exists());
        assert_eq!(
            fs::read_to_string(dir.path.join("microphone.txt"))
                .unwrap()
                .trim(),
            "Проверка"
        );
    }
}
