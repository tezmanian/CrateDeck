//! AI stem separation with ONNX Runtime (`ort`) and Demucs models that are
//! downloaded from Hugging Face on demand.
//!
//! * Models live in the user data folder (`<data>/CrateDeck/Models`), never
//!   in the project. Each download is verified against the SHA-256 that
//!   Hugging Face publishes for the LFS file.
//! * Model contract (HTDemucs ONNX conversions by `smank/htdemucs-onnx`,
//!   MIT): input `[1, 2, S]` float32 planar stereo at 44.1 kHz → output
//!   `[1, 4, 2, S]` in the order drums, bass, other, vocals. STFT/iSTFT are
//!   part of the graph.
//! * Long tracks are processed in segments of `S` samples with 25 %
//!   overlap and triangular cross-fades (like Demucs' own `apply_model`).
//!   Only one segment of floating point accumulators is kept in memory.
//! * The result plugs into the same [`StemSeparator`] interface as the DSP
//!   separator, so cache, batch pre-computation and decks are unchanged.

use crate::i18n::tr;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use analysis::stems::{StemSeparator, StemSet};
use ort::session::{builder::GraphOptimizationLevel, Session};
use sha2::{Digest, Sha256};

use crate::config;

/// A downloadable model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelInfo {
    /// Stable id (stored in the settings).
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Short description.
    pub description: &'static str,
    /// Hugging Face repository.
    pub repo: &'static str,
    /// File in the repository.
    pub file: &'static str,
    /// Size in bytes.
    pub size: u64,
    /// SHA-256 of the file (hex).
    pub sha256: &'static str,
}

/// Models offered in the settings.
pub const MODELS: [ModelInfo; 2] = [
    ModelInfo {
        id: "htdemucs",
        name: "HTDemucs",
        description: "Demucs v4, 4 Stems – guter Kompromiss aus Qualität und Tempo",
        repo: "smank/htdemucs-onnx",
        file: "htdemucs.onnx",
        size: 304_321_552,
        sha256: "d2b401f322558cd57d67a752ed7be3fa55178a0626011eda8ac7bb74e17280c0",
    },
    ModelInfo {
        id: "htdemucs_ft",
        name: "HTDemucs FT",
        description: "Fein abgestimmte Variante – beste Qualität, etwa 4× langsamer",
        repo: "smank/htdemucs-onnx",
        file: "htdemucs_ft.onnx",
        size: 810_972_210,
        sha256: "f44c3550b1c78a7fab905cad1cccedcf1f149a4cd2ce17e3eb0b7841e31ffca3",
    },
];

/// Look up a model by id.
pub fn model(id: &str) -> Option<&'static ModelInfo> {
    MODELS.iter().find(|m| m.id == id)
}

/// Folder for downloaded models (user data, outside the project).
pub fn models_dir() -> PathBuf {
    config::data_dir().join("Models")
}

/// Local path of a model file.
pub fn model_path(m: &ModelInfo) -> PathBuf {
    models_dir().join(m.file)
}

/// Is the model downloaded completely?
pub fn is_installed(m: &ModelInfo) -> bool {
    std::fs::metadata(model_path(m)).is_ok_and(|md| md.len() == m.size)
}

/// Download URL on Hugging Face.
pub fn url(m: &ModelInfo) -> String {
    format!("https://huggingface.co/{}/resolve/main/{}", m.repo, m.file)
}

/// Download a model with progress (`done` bytes, `total` bytes) and verify
/// its checksum. Runs on a background thread.
pub fn download(
    m: &ModelInfo,
    progress: &dyn Fn(u64, u64),
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let dir = models_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = model_path(m);
    let part = target.with_extension("onnx.part");
    let resp = ureq::get(&url(m))
        .set(
            "User-Agent",
            concat!("CrateDeck/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .map_err(|e| tf!("Download fehlgeschlagen: {e}", "Download failed: {e}"))?;
    let total = resp
        .header("Content-Length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(m.size);
    let mut reader = resp.into_reader();
    let mut file =
        std::io::BufWriter::new(std::fs::File::create(&part).map_err(|e| e.to_string())?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = std::fs::remove_file(&part);
            return Err("abgebrochen".into());
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done, total);
    }
    file.flush().map_err(|e| e.to_string())?;
    drop(file);
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if digest != m.sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(
            tr("Prüfsumme stimmt nicht – Download beschädigt, bitte erneut versuchen").into(),
        );
    }
    std::fs::rename(&part, &target).map_err(|e| e.to_string())?;
    tracing::info!("Modell heruntergeladen: {}", target.display());
    Ok(target)
}

/// Delete a downloaded model.
pub fn remove(m: &ModelInfo) {
    let _ = std::fs::remove_file(model_path(m));
}

/// Loaded models, shared by the batch worker and the deck loaders (loading
/// takes seconds, so each model is loaded once).
pub fn separator(m: &'static ModelInfo) -> Result<std::sync::Arc<OnnxSeparator>, String> {
    use std::collections::HashMap;
    use std::sync::{Arc, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<&'static str, Arc<OnnxSeparator>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(s) = cache.lock().ok().and_then(|c| c.get(m.id).cloned()) {
        return Ok(s);
    }
    if !is_installed(m) {
        return Err(tf!(
            "Modell {} ist nicht heruntergeladen",
            "Model {} is not downloaded",
            m.name
        ));
    }
    let s = Arc::new(OnnxSeparator::load(m)?);
    if let Ok(mut c) = cache.lock() {
        c.insert(m.id, s.clone());
    }
    Ok(s)
}

/// Progress of a running model download (shared with the GUI).
#[derive(Debug, Default)]
pub struct DownloadState {
    /// Bytes received.
    pub done: std::sync::atomic::AtomicU64,
    /// Total bytes.
    pub total: std::sync::atomic::AtomicU64,
    /// Finished (successfully or not).
    pub finished: AtomicBool,
    /// Error text, if it failed.
    pub error: Mutex<Option<String>>,
    /// Set to abort.
    pub cancel: AtomicBool,
}

/// Start downloading a model in the background.
pub fn start_download(
    m: &'static ModelInfo,
    ctx: eframe::egui::Context,
) -> std::sync::Arc<DownloadState> {
    let state = std::sync::Arc::new(DownloadState::default());
    state.total.store(m.size, Ordering::Relaxed);
    let st = state.clone();
    let _ = std::thread::Builder::new()
        .name("cratedeck-model-download".into())
        .spawn(move || {
            let r = download(
                m,
                &|d, t| {
                    st.done.store(d, Ordering::Relaxed);
                    st.total.store(t, Ordering::Relaxed);
                    ctx.request_repaint();
                },
                &st.cancel,
            );
            if let Err(e) = r {
                if let Ok(mut err) = st.error.lock() {
                    *err = Some(e);
                }
            }
            st.finished.store(true, Ordering::Relaxed);
            ctx.request_repaint();
        });
    state
}

/// Sample rate the Demucs models expect.
const MODEL_RATE: u32 = 44_100;
/// Default segment length if the model has a dynamic input (7.8 s).
const DEFAULT_SEGMENT: usize = 343_980;

/// Stem separator running a Demucs ONNX model.
pub struct OnnxSeparator {
    session: Mutex<Session>,
    name: String,
    input: String,
    segment: usize,
}

impl OnnxSeparator {
    /// Load a model (takes a few seconds).
    pub fn load(m: &ModelInfo) -> Result<Self, String> {
        let threads = std::thread::available_parallelism()
            .map(|n| (n.get() / 2).max(1))
            .unwrap_or(2);
        let session = Session::builder()
            .and_then(|b| b.with_optimization_level(GraphOptimizationLevel::Level3))
            .and_then(|b| b.with_intra_threads(threads))
            .and_then(|b| b.commit_from_file(model_path(m)))
            .map_err(|e| {
                tf!(
                    "Modell konnte nicht geladen werden: {e}",
                    "Model could not be loaded: {e}"
                )
            })?;
        let input = session
            .inputs
            .first()
            .map(|i| i.name.clone())
            .ok_or(tr("Modell hat keinen Eingang"))?;
        let segment = session
            .inputs
            .first()
            .and_then(|i| i.input_type.tensor_shape())
            .and_then(|s| s.last().copied())
            .filter(|&n| n > 0)
            .map(|n| n as usize)
            .unwrap_or(DEFAULT_SEGMENT);
        tracing::info!(
            "KI-Modell {} geladen (Segment {} Samples, {threads} Threads)",
            m.name,
            segment
        );
        Ok(Self {
            session: Mutex::new(session),
            name: format!("KI: {}", m.name),
            input,
            segment,
        })
    }

    /// Run one segment. `planar` is `[2 × segment]`; returns `[4 × 2 × segment]`.
    fn run_segment(&self, planar: Vec<f32>) -> Result<Vec<f32>, String> {
        let s = self.segment;
        let tensor =
            ort::value::Tensor::from_array(([1usize, 2, s], planar)).map_err(|e| e.to_string())?;
        let mut session = self
            .session
            .lock()
            .map_err(|_| "Modell blockiert".to_string())?;
        let outputs = session
            .run(ort::inputs![self.input.as_str() => tensor])
            .map_err(|e| {
                tf!(
                    "KI-Berechnung fehlgeschlagen: {e}",
                    "AI computation failed: {e}"
                )
            })?;
        let (_, data) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        if data.len() < 4 * 2 * s {
            return Err(tf!(
                "Unerwartete Modellausgabe ({} Werte)",
                "Unexpected model output ({} values)",
                data.len()
            ));
        }
        Ok(data[..4 * 2 * s].to_vec())
    }
}

impl StemSeparator for OnnxSeparator {
    fn name(&self) -> &str {
        &self.name
    }

    fn separate(
        &self,
        interleaved: &[f32],
        sample_rate: u32,
        progress: &dyn Fn(f32),
        cancel: &AtomicBool,
    ) -> Result<StemSet, String> {
        // Model works at 44.1 kHz.
        let resampled;
        let input: &[f32] = if sample_rate == MODEL_RATE {
            interleaved
        } else {
            resampled = core_audio::track::resample_stereo(interleaved, sample_rate, MODEL_RATE);
            &resampled
        };
        let frames = input.len() / 2;
        let s = self.segment;
        let hop = s * 3 / 4;
        // Triangular weights for the cross-fade.
        let weight: Vec<f32> = (0..s)
            .map(|i| {
                let a = (i + 1) as f32;
                let b = (s - i) as f32;
                a.min(b) / (s as f32 / 2.0)
            })
            .collect();
        // Streaming overlap-add: accumulators for one segment.
        // Stored stems: 0 = vocals, 1 = drums, 2 = bass (model order: drums, bass, other, vocals).
        const MAP: [(usize, usize); 3] = [(3, 0), (0, 1), (1, 2)];
        let mut acc = vec![0.0f32; 3 * 2 * s];
        let mut wsum = vec![0.0f32; s];
        let mut out: [Vec<i16>; 3] = std::array::from_fn(|_| Vec::with_capacity(frames * 2));
        let mut emitted = 0usize;
        let mut start = 0usize;
        let steps = frames.div_ceil(hop).max(1);
        let mut step = 0;
        let emit = |acc: &[f32], wsum: &[f32], n: usize, out: &mut [Vec<i16>; 3]| {
            for (k, o) in out.iter_mut().enumerate() {
                for i in 0..n {
                    let w = wsum[i].max(1e-6);
                    for ch in 0..2 {
                        let v = acc[(k * 2 + ch) * s + i] / w;
                        o.push((v.clamp(-1.0, 1.0) * 32_767.0).round() as i16);
                    }
                }
            }
        };
        while start < frames {
            if cancel.load(Ordering::Relaxed) {
                return Err("abgebrochen".into());
            }
            let mut planar = vec![0.0f32; 2 * s];
            for i in 0..s.min(frames - start) {
                planar[i] = input[(start + i) * 2];
                planar[s + i] = input[(start + i) * 2 + 1];
            }
            let y = self.run_segment(planar)?;
            for &(src, dst) in &MAP {
                for ch in 0..2 {
                    let so = (src * 2 + ch) * s;
                    let d = (dst * 2 + ch) * s;
                    for i in 0..s {
                        acc[d + i] += y[so + i] * weight[i];
                    }
                }
            }
            for i in 0..s {
                wsum[i] += weight[i];
            }
            step += 1;
            progress(step as f32 / steps as f32);
            let next = start + hop;
            if next >= frames {
                // Last segment: emit the rest.
                emit(&acc, &wsum, frames - emitted, &mut out);
                emitted = frames;
                break;
            }
            // The first `hop` samples of the window are final now.
            emit(&acc, &wsum, hop, &mut out);
            emitted += hop;
            acc.chunks_mut(s).for_each(|c| {
                c.copy_within(hop.., 0);
                c[s - hop..].fill(0.0);
            });
            wsum.copy_within(hop.., 0);
            wsum[s - hop..].fill(0.0);
            start = next;
        }
        debug_assert_eq!(emitted, frames);
        // Back to the caller's sample rate.
        let [mut vocals, mut drums, mut bass] = out;
        if sample_rate != MODEL_RATE {
            let back = |v: &[i16]| -> Vec<i16> {
                let f: Vec<f32> = v.iter().map(|&x| x as f32 / 32_768.0).collect();
                let r = core_audio::track::resample_stereo(&f, MODEL_RATE, sample_rate);
                let mut o: Vec<i16> = r
                    .iter()
                    .map(|x| (x.clamp(-1.0, 1.0) * 32_767.0).round() as i16)
                    .collect();
                o.resize(interleaved.len(), 0);
                o
            };
            vocals = back(&vocals);
            drums = back(&drums);
            bass = back(&bass);
        }
        progress(1.0);
        Ok(StemSet {
            vocals,
            drums,
            bass,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Print the model's input/output signature and per-slot levels.
    #[test]
    #[ignore]
    fn inspect_model() {
        let m = model("htdemucs").unwrap();
        let sep = OnnxSeparator::load(m).unwrap();
        {
            let s = sep.session.lock().unwrap();
            for i in &s.inputs {
                eprintln!("input {} {:?}", i.name, i.input_type);
            }
            for o in &s.outputs {
                eprintln!("output {} {:?}", o.name, o.output_type);
            }
        }
        let s = sep.segment;
        let spec = crate::demo::DemoSpec {
            seconds: 10.0,
            ..crate::demo::DEMOS[1]
        };
        let x = crate::demo::render(&spec, 44_100);
        let mut planar = vec![0.0f32; 2 * s];
        for i in 0..s.min(x.len() / 2) {
            planar[i] = x[i * 2];
            planar[s + i] = x[i * 2 + 1];
        }
        let y = sep.run_segment(planar).unwrap();
        for k in 0..8 {
            let r = (y[k * s..(k + 1) * s].iter().map(|v| v * v).sum::<f32>() / s as f32).sqrt();
            eprintln!("slot {k} rms {r:.4}");
        }
    }

    /// End-to-end check with the real model (downloads ~300 MB once into the
    /// user data folder). Run with
    /// `cargo test --release ai_stems -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn htdemucs_separates_demo_track() {
        let m = model("htdemucs").unwrap();
        if !is_installed(m) {
            let last = std::sync::atomic::AtomicU64::new(0);
            download(
                m,
                &|d, t| {
                    let pct = d * 100 / t.max(1);
                    if pct != last.swap(pct, Ordering::Relaxed) && pct % 10 == 0 {
                        eprintln!("download {pct} %");
                    }
                },
                &AtomicBool::new(false),
            )
            .unwrap();
        }
        let sep = OnnxSeparator::load(m).unwrap();
        // 20 s of a demo groove (kick, hats, bass, pads – no vocals) at 48 kHz.
        let spec = crate::demo::DemoSpec {
            seconds: 20.0,
            ..crate::demo::DEMOS[1]
        };
        let x = crate::demo::render(&spec, 48_000);
        let t0 = std::time::Instant::now();
        let set = sep
            .separate(&x, 48_000, &|_| {}, &AtomicBool::new(false))
            .unwrap();
        eprintln!("separated 20 s in {:.1} s", t0.elapsed().as_secs_f32());
        assert_eq!(set.drums.len(), x.len());
        let rms = |v: &[i16]| {
            (v.iter().map(|&s| (s as f64 / 32768.0).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
        };
        let orig = (x.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt();
        let (v, d, b) = (rms(&set.vocals), rms(&set.drums), rms(&set.bass));
        eprintln!("rms original {orig:.4} vocals {v:.4} drums {d:.4} bass {b:.4}");
        // An instrumental without voice: (almost) nothing in vocals, the
        // rhythm section (kick + plucked synth bass) carries the energy.
        // Demucs may file the synthetic plucked bass under drums.
        assert!(d + b > orig * 0.5, "drums/bass missing");
        assert!(v < orig * 0.05, "too much in vocals");
    }
}
