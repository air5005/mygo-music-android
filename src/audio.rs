mod stream;

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source};
use stream::StreamState;

pub use stream::ProgressiveSource;

pub struct AudioPlayer {
    // Drop the sink before its output stream.
    sink: Option<Sink>,
    output: Option<OutputStream>,
    duration: Option<Duration>,
    progressive: Option<Arc<StreamState>>,
    volume: f32,
}

impl Default for AudioPlayer {
    fn default() -> Self {
        Self {
            sink: None,
            output: None,
            duration: None,
            progressive: None,
            volume: 1.0,
        }
    }
}

impl AudioPlayer {
    pub fn play_file(&mut self, path: &Path, start: Duration) -> Result<()> {
        let file = File::open(path).with_context(|| format!("打开音频文件 {}", path.display()))?;
        let len = file.metadata()?.len();
        let extension = path.extension().and_then(|ext| ext.to_str());
        let source = decoder(BufReader::new(file), len, extension)
            .with_context(|| format!("解码音频文件 {}", path.display()))?;
        self.play(source, start, None)
    }

    pub fn play_stream(&mut self, source: ProgressiveSource) -> Result<()> {
        let state = source.state();
        self.play(source, Duration::ZERO, Some(state))
    }

    fn play(
        &mut self,
        source: impl Source + Send + 'static,
        start: Duration,
        progressive: Option<Arc<StreamState>>,
    ) -> Result<()> {
        // Fragmented MP4 often leaves the movie header duration at zero.
        let duration = source
            .total_duration()
            .filter(|duration| !duration.is_zero());
        if self.output.is_none() {
            self.output =
                Some(OutputStreamBuilder::open_default_stream().context("打开系统音频输出设备")?);
        }
        let output = self.output.as_ref().context("系统音频输出设备未初始化")?;
        let sink = Sink::connect_new(output.mixer());
        sink.set_volume(self.volume);
        sink.pause();
        sink.append(source);
        if !start.is_zero() {
            sink.try_seek(start)
                .map_err(|error| anyhow!("恢复音频播放位置: {error}"))?;
        }
        if let Some(previous) = std::mem::replace(&mut self.progressive, progressive) {
            previous.cancel();
        }
        self.sink = Some(sink);
        self.duration = duration;
        self.resume();
        Ok(())
    }

    pub fn pause(&self) {
        if let Some(sink) = &self.sink {
            sink.pause();
        }
    }

    pub fn resume(&self) {
        if let Some(sink) = &self.sink {
            sink.play();
        }
    }

    pub fn stop(&mut self) {
        if let Some(stream) = self.progressive.take() {
            stream.cancel();
        }
        self.sink = None;
        self.duration = None;
    }

    pub fn seek(&self, position: Duration) -> Result<()> {
        if self.progressive.is_some() {
            return Err(anyhow!("流式播放不支持拖动进度"));
        }
        self.sink
            .as_ref()
            .filter(|sink| !sink.empty())
            .context("当前没有可定位的音频")?
            .try_seek(position)
            .map_err(|error| anyhow!("定位音频播放位置: {error}"))
    }

    pub fn set_volume(&mut self, volume: f32) {
        if !volume.is_finite() {
            return;
        }
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(sink) = &self.sink {
            sink.set_volume(self.volume);
        }
    }

    pub fn position(&self) -> Duration {
        self.sink.as_ref().map(Sink::get_pos).unwrap_or_default()
    }

    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    pub fn is_paused(&self) -> bool {
        self.sink.as_ref().is_none_or(Sink::is_paused)
    }

    pub fn is_loaded(&self) -> bool {
        self.sink.is_some()
    }

    pub fn can_seek(&self) -> bool {
        self.progressive.is_none() && self.sink.as_ref().is_some_and(|sink| !sink.empty())
    }

    pub fn take_stream_error(&self) -> Option<String> {
        self.progressive.as_ref()?.take_error()
    }

    pub fn has_ended(&self) -> bool {
        self.sink.as_ref().is_some_and(Sink::empty)
    }
}

fn decoder<R: Read + Seek + Send + Sync + 'static>(
    reader: R,
    byte_len: u64,
    extension: Option<&str>,
) -> Result<Decoder<R>> {
    let mut decoder = Decoder::builder()
        .with_data(reader)
        .with_byte_len(byte_len)
        .with_seekable(true)
        .with_gapless(true);
    if let Some(extension) = extension {
        decoder = decoder.with_hint(extension);
    }
    Ok(decoder.build()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::path::PathBuf;

    #[test]
    fn decodes_pcm_wav() -> Result<()> {
        let wav = b"RIFF\x28\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x40\x1f\x00\x00\x80\x3e\x00\x00\x02\x00\x10\x00data\x04\x00\x00\x00\x00\x40\x00\xc0";
        let source = decoder(Cursor::new(wav), wav.len() as u64, Some("wav"))?;
        assert_eq!(source.total_duration(), Some(Duration::from_micros(250)));
        assert_eq!(source.collect::<Vec<_>>(), [0.5, -0.5]);
        Ok(())
    }

    #[test]
    #[ignore = "reads the audio fixtures from the upstream checkout"]
    fn replay_upstream_audio() -> Result<()> {
        let fixtures = std::env::var_os("MYGO_AUDIO_FIXTURES")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".reference/upstream/internal/player/testdata"));
        for (name, frames, exact_seek) in [
            ("seek.mp3", 220_500, false),
            ("seek.ogg", 220_544, false),
            ("seek.flac", 220_500, true),
            ("seek.m4a", 88_200, true),
            ("seek-aac.m4a", 134_144, false),
            ("seek-aac-frag.m4a", 134_144, false),
            ("seek-flac-frag.m4a", 220_500, false),
            ("seek.aac", 134_144, false),
        ] {
            let file = fixtures.join(name);
            let extension = file.extension().and_then(|ext| ext.to_str());
            let size = file.metadata()?.len();
            let decoded = decoder(BufReader::new(File::open(&file)?), size, extension)?;
            assert_eq!(decoded.channels(), 2, "{name}");
            assert_eq!(decoded.sample_rate(), 44_100, "{name}");
            let all: Vec<_> = decoded.collect();
            assert_eq!(all.len(), frames * 2, "{name}");

            let mut seek = decoder(BufReader::new(File::open(&file)?), size, extension)?;
            seek.try_seek(Duration::from_secs(1))
                .map_err(|error| anyhow!("{name}: {error}"))?;
            let samples: Vec<_> = seek.take(4096).collect();
            assert_eq!(samples.len(), 4096, "{name}");
            if exact_seek {
                assert_eq!(samples, all[88_200..88_200 + 4096], "{name}");
            }
        }
        Ok(())
    }
}
