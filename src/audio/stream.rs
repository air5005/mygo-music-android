use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rodio::Source;
use rtrb::{Consumer, Producer, RingBuffer};
use symphonia::core::audio::{SampleBuffer, SignalSpec};
use symphonia::core::codecs::{CODEC_TYPE_NULL, Decoder, DecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

const BUFFER_FRAMES: usize = 96_000;

pub struct ProgressiveSource {
    pcm: Consumer<f32>,
    state: Arc<StreamState>,
    channels: u16,
    rate: u32,
    silent_samples: u16,
}

impl ProgressiveSource {
    /// Probe and decode the first packet on the caller's loader thread.
    pub fn open(reader: impl Read + Send + 'static, extension: Option<&str>) -> Result<Self> {
        let mut engine = DecoderEngine::open(reader, extension)?;
        let first = engine.next_block()?.context("音源没有音频数据")?;
        let channels = first.spec.channels.count() as u16;
        let rate = first.spec.rate;
        if channels == 0 || rate == 0 || first.samples.len() > BUFFER_FRAMES * usize::from(channels)
        {
            bail!("不支持的音源采样参数");
        }
        let (mut producer, pcm) = RingBuffer::new(BUFFER_FRAMES * usize::from(channels));
        producer
            .write_chunk_uninit(first.samples.len())
            .context("分配音频缓冲区")?
            .fill_from_iter(first.samples.samples().iter().copied());

        let state = Arc::new(StreamState::default());
        let worker_state = state.clone();
        thread::Builder::new()
            .name("mygo-progressive-decoder".into())
            .spawn(move || {
                let result = fill_pcm(engine, producer, channels, &worker_state);
                if let Err(error) = result
                    && let Ok(mut message) = worker_state.error.lock()
                {
                    *message = Some(error.to_string());
                }
                worker_state.complete.store(true, Ordering::Release);
            })
            .context("启动流式音频解码线程")?;

        Ok(Self {
            pcm,
            state,
            channels,
            rate,
            silent_samples: 0,
        })
    }

    pub(super) fn state(&self) -> Arc<StreamState> {
        self.state.clone()
    }
}

impl Iterator for ProgressiveSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.silent_samples > 0 {
            self.silent_samples -= 1;
            return Some(0.0);
        }
        if let Ok(sample) = self.pcm.pop() {
            return Some(sample);
        }
        if self.state.complete.load(Ordering::Acquire) {
            return self.pcm.pop().ok();
        }
        // Silence for a complete interleaved frame keeps channel order intact.
        self.silent_samples = self.channels - 1;
        Some(0.0)
    }
}

impl Source for ProgressiveSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

impl Drop for ProgressiveSource {
    fn drop(&mut self) {
        self.state.cancel();
    }
}

#[derive(Default)]
pub(super) struct StreamState {
    cancelled: AtomicBool,
    complete: AtomicBool,
    error: Mutex<Option<String>>,
}

impl StreamState {
    pub(super) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub(super) fn take_error(&self) -> Option<String> {
        if !self.complete.load(Ordering::Acquire) {
            return None;
        }
        self.error.lock().ok()?.take()
    }
}

fn fill_pcm(
    mut engine: DecoderEngine,
    mut producer: Producer<f32>,
    channels: u16,
    state: &StreamState,
) -> Result<()> {
    let channels = usize::from(channels);
    while !state.cancelled.load(Ordering::Acquire) {
        let Some(block) = engine.next_block()? else {
            break;
        };
        let mut pending = block.samples.samples();
        while !pending.is_empty() && !state.cancelled.load(Ordering::Acquire) {
            let available = producer.slots().min(pending.len());
            let count = available - available % channels;
            if count == 0 {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            let (ready, rest) = pending.split_at(count);
            producer
                .write_chunk_uninit(count)
                .context("填充音频缓冲区")?
                .fill_from_iter(ready.iter().copied());
            pending = rest;
        }
    }
    Ok(())
}

// Symphonia requires a Sync reader even though each stream is decoded by one thread.
struct SerialReader<R>(Mutex<R>);

impl<R: Read> Read for SerialReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0
            .get_mut()
            .map_err(|_| io::Error::other("音源读取失败"))?
            .read(buffer)
    }
}

struct SampleBlock {
    spec: SignalSpec,
    samples: SampleBuffer<f32>,
}

struct DecoderEngine {
    format: Box<dyn FormatReader>,
    codec: Box<dyn Decoder>,
    track_id: u32,
    block: Option<SampleBlock>,
}

impl DecoderEngine {
    fn open(reader: impl Read + Send + 'static, extension: Option<&str>) -> Result<Self> {
        let reader = ReadOnlySource::new(SerialReader(Mutex::new(reader)));
        let stream = MediaSourceStream::new(Box::new(reader), MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(extension) = extension {
            hint.with_extension(extension);
        }
        let format = symphonia::default::get_probe()
            .format(
                &hint,
                stream,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .context("识别流式音源格式")?
            .format;
        let track = format
            .default_track()
            .filter(|track| track.codec_params.codec != CODEC_TYPE_NULL)
            .context("音源没有已知的音轨")?;
        let track_id = track.id;
        let codec = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .context("打开流式音源解码器")?;

        Ok(Self {
            format,
            codec,
            track_id,
            block: None,
        })
    }

    fn next_block(&mut self) -> Result<Option<&SampleBlock>> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(error)) if error.kind() == io::ErrorKind::UnexpectedEof => {
                    return Ok(None);
                }
                Err(error) => return Err(error).context("读取流式音源数据包"),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let audio = match self.codec.decode(&packet) {
                Ok(audio) if audio.frames() != 0 => audio,
                Ok(_) | Err(Error::DecodeError(_)) => continue,
                Err(error) => return Err(error).context("解码流式音源数据包"),
            };
            let spec = *audio.spec();
            if self.block.as_ref().is_some_and(|block| block.spec != spec) {
                bail!("音源播放时更改了采样率或声道");
            }
            if self.block.as_ref().is_none_or(|block| {
                block.samples.capacity() < audio.capacity() * spec.channels.count()
            }) {
                self.block = Some(SampleBlock {
                    spec,
                    samples: SampleBuffer::new(audio.capacity() as u64, spec),
                });
            }
            let block = self.block.as_mut().context("分配音频解码区")?;
            block.samples.copy_interleaved_ref(audio);
            return Ok(self.block.as_ref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Cursor;
    use std::path::PathBuf;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Instant;

    fn wav(frames: u32) -> Vec<u8> {
        let bytes = frames * 4;
        let mut data = b"RIFF".to_vec();
        data.extend((bytes + 36).to_le_bytes());
        data.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0\x40\x1f\0\0\0\x7d\0\0\x04\0\x10\0data");
        data.extend(bytes.to_le_bytes());
        for _ in 0..frames {
            data.extend([0x00, 0x40, 0x00, 0xc0]);
        }
        data
    }

    fn wait_until_end(source: &ProgressiveSource) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(4);
        while !source.state.complete.load(Ordering::Acquire) {
            if Instant::now() >= deadline {
                bail!("audio producer timed out");
            }
            thread::sleep(Duration::from_millis(3));
        }
        if let Some(error) = source.state.take_error() {
            bail!(error);
        }
        Ok(())
    }

    #[test]
    fn reads_wave_from_nonseekable_input() -> Result<()> {
        let input: Box<dyn Read + Send> = Box::new(Cursor::new(wav(2400)));
        let source = ProgressiveSource::open(input, Some("wav"))?;
        assert_eq!(source.channels(), 2);
        assert_eq!(source.sample_rate(), 8000);
        wait_until_end(&source)?;
        let samples: Vec<_> = source.collect();
        assert_eq!(samples.len(), 4800);
        assert!(
            samples
                .as_chunks::<2>()
                .0
                .iter()
                .all(|stereo| *stereo == [0.5, -0.5])
        );
        Ok(())
    }

    #[test]
    #[ignore = "reads the audio fixtures from the upstream checkout"]
    fn replay_upstream_progressive_audio() -> Result<()> {
        let fixtures = std::env::var_os("MYGO_AUDIO_FIXTURES")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".reference/upstream/internal/player/testdata"));
        for name in ["seek.mp3", "seek.ogg", "seek.aac"] {
            let file = fixtures.join(name);
            let extension = file.extension().and_then(|ext| ext.to_str());
            let mut source = ProgressiveSource::open(File::open(&file)?, extension)?;
            assert_eq!(source.channels(), 2, "{name}");
            assert_eq!(source.sample_rate(), 44_100, "{name}");
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut samples = 0;
            while Instant::now() < deadline {
                while source.pcm.pop().is_ok() {
                    samples += 1;
                }
                if source.state.complete.load(Ordering::Acquire) && source.pcm.is_empty() {
                    wait_until_end(&source)?;
                    break;
                }
                thread::sleep(Duration::from_millis(3));
            }
            assert!(source.state.complete.load(Ordering::Acquire), "{name}");
            assert!(samples >= 2 * 44_100 * 3, "{name}: {samples} samples");
        }
        Ok(())
    }

    struct GatedReader {
        initial: Cursor<Vec<u8>>,
        remaining: Cursor<Vec<u8>>,
        gate: Option<(Sender<()>, Receiver<()>)>,
    }

    impl Read for GatedReader {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            if self.initial.position() < self.initial.get_ref().len() as u64 {
                return self.initial.read(output);
            }
            if let Some((entered, resume)) = self.gate.take() {
                entered.send(()).map_err(io::Error::other)?;
                resume
                    .recv_timeout(Duration::from_secs(4))
                    .map_err(io::Error::other)?;
            }
            self.remaining.read(output)
        }
    }

    #[test]
    fn stalled_reader_outputs_silence_without_reordering_channels() -> Result<()> {
        let mut data = wav(20_000);
        let remaining = data.split_off(32_768);
        let (entered, blocked) = channel();
        let (resume, release) = channel();
        let input = GatedReader {
            initial: Cursor::new(data),
            remaining: Cursor::new(remaining),
            gate: Some((entered, release)),
        };
        let mut source = ProgressiveSource::open(input, Some("wav"))?;
        blocked.recv_timeout(Duration::from_secs(3))?;
        let buffered = source.pcm.slots();
        assert!(buffered > 0 && buffered % 2 == 0);
        let played: Vec<_> = source.by_ref().take(buffered).collect();
        assert!(
            played
                .as_chunks::<2>()
                .0
                .iter()
                .all(|stereo| *stereo == [0.5, -0.5])
        );
        assert_eq!(source.next(), Some(0.0));
        resume.send(())?;
        wait_until_end(&source)?;
        assert_eq!(source.next(), Some(0.0));
        let remaining: Vec<_> = source.collect();
        assert!(
            remaining
                .as_chunks::<2>()
                .0
                .iter()
                .all(|stereo| *stereo == [0.5, -0.5])
        );
        assert_eq!(buffered + remaining.len(), 40_000);
        Ok(())
    }
}
