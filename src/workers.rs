//! Background work: track loading, analysis, folder import and watching.
//!
//! Everything here runs off the GUI thread and reports back through one
//! channel of [`WorkerMsg`]s that the GUI drains every frame.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use analysis::{AnalysisResult, BpmOptions, WavePoint, WaveformData};
use core_audio::TrackBuffer;
use crossbeam_channel::{Receiver, Sender};
use library::{external::ExternalLibrary, Track, TrackId};

/// Display information about a loaded track.
#[derive(Clone)]
pub struct LoadedTrack {
    /// Library id (0 for files outside the library).
    pub id: TrackId,
    /// Title.
    pub title: String,
    /// Artist.
    pub artist: String,
    /// Camelot key.
    pub key: String,
    /// Track tempo.
    pub bpm: f64,
    /// First beat.
    pub grid_offset: f64,
    /// Beatgrid (one marker = constant tempo; shared with the engine).
    pub grid: Arc<analysis::grid::BeatGrid>,
    /// Duration in seconds.
    pub duration: f64,
    /// Detail waveform.
    pub wave: Arc<WaveformData>,
    /// Overview waveform (fixed resolution).
    pub overview: Arc<Vec<WavePoint>>,
    /// The decoded audio (kept for re-sending after a device change).
    pub buffer: Arc<TrackBuffer>,
}

/// What the GUI asks a loader to do.
pub struct LoadRequest {
    /// Target deck.
    pub deck: usize,
    /// Generation counter (newer requests win).
    pub gen: u64,
    /// Track metadata.
    pub track: Track,
    /// Engine sample rate.
    pub sample_rate: u32,
    /// Analyse after decoding.
    pub analyze: bool,
    /// BPM range.
    pub bpm: BpmOptions,
    /// Separate stems afterwards (with a cancel flag for newer loads).
    pub stems: Option<Arc<AtomicBool>>,
    /// Store live-separated stems in the cache.
    pub save_stems: bool,
    /// AI model for live separation (None = DSP).
    pub ai_model: Option<&'static crate::ai_stems::ModelInfo>,
}

/// Messages from workers to the GUI.
pub enum WorkerMsg {
    /// A track is decoded and ready for a deck.
    Loaded {
        /// Deck.
        deck: usize,
        /// Request generation.
        gen: u64,
        /// The track.
        info: Box<LoadedTrack>,
    },
    /// Loading failed.
    LoadFailed {
        /// Deck.
        deck: usize,
        /// Request generation.
        gen: u64,
        /// Error text.
        error: String,
    },
    /// Analysis finished.
    Analyzed {
        /// Track id.
        track: TrackId,
        /// Result.
        result: AnalysisResult,
    },
    /// Analysis failed (file unreadable).
    AnalysisFailed {
        /// Track id.
        track: TrackId,
    },
    /// Folder import progress.
    ImportProgress {
        /// Files read.
        done: usize,
        /// Files found.
        total: usize,
    },
    /// Folder import finished.
    ImportDone {
        /// Scanned tracks.
        tracks: Vec<Track>,
        /// Folder (to remember/watch), if any.
        folder: Option<PathBuf>,
    },
    /// A Rekordbox/Traktor library was parsed.
    External(Result<ExternalLibrary, String>),
    /// Stem separation progress (0..1).
    StemProgress {
        /// Deck.
        deck: usize,
        /// Request generation.
        gen: u64,
        /// Progress.
        progress: f32,
    },
    /// Stems are ready.
    StemsReady {
        /// Deck.
        deck: usize,
        /// Request generation.
        gen: u64,
        /// The stems.
        stems: Arc<core_audio::track::StemBuffers>,
        /// Where they came from (for display).
        source: String,
    },
    /// Loudness of a loaded track was measured.
    Loudness {
        /// Deck.
        deck: usize,
        /// Request generation.
        gen: u64,
        /// Track id.
        track: TrackId,
        /// Integrated loudness (LUFS).
        lufs: f64,
    },
    /// Stems of a track were stored in the cache.
    StemsCached {
        /// Track id.
        track: TrackId,
        /// Separator that produced them.
        source: String,
    },
    /// New audio files appeared in a watched folder.
    NewFiles(Vec<PathBuf>),
    /// Files or folders were removed or renamed in a watched folder.
    FilesGone,
    /// Vocal regions of a track found from its vocal stem.
    Vocals {
        /// Track id.
        track: TrackId,
        /// Regions (start, end) in seconds; `None` = stem unreadable.
        regions: Option<Vec<(f64, f64)>>,
    },
    /// Analysis stopped because the drive of the file went away.
    AnalysisDeferred {
        /// Track id.
        track: TrackId,
    },
    /// Stem job stopped because the drive of the file went away.
    StemsDeferred {
        /// Track id.
        track: TrackId,
    },
    /// A sampler slot is decoded.
    SampleReady {
        /// Slot.
        slot: usize,
        /// Request generation.
        gen: u64,
        /// Audio at the engine rate.
        buffer: Arc<core_audio::sampler::SampleBuffer>,
        /// Length in beats from the name or tempo analysis.
        beats_guess: Option<f32>,
    },
    /// A recorded sample (or a deck loop) was written to a file.
    SampleRecorded {
        /// Target slot.
        slot: usize,
        /// Length in beats.
        beats: Option<f32>,
        /// File or error.
        result: Result<PathBuf, String>,
    },
    /// Peaks of a file for the slot editor.
    EditorWave {
        /// Slot.
        slot: usize,
        /// Column peaks.
        peaks: Arc<Vec<f32>>,
        /// Decoded file (interleaved stereo) for "Normalise".
        samples: Arc<Vec<f32>>,
        /// Its sample rate.
        sample_rate: u32,
    },
    /// A sample is decoded for the headphone preview.
    PreviewReady(Arc<core_audio::sampler::SampleBuffer>, PathBuf),
    /// The sample folders were scanned.
    SamplesScanned(Vec<(PathBuf, crate::samples::SampleMeta)>),
    /// Something changed in a sample folder.
    SamplesChanged,
    /// A sampler slot could not be loaded.
    SampleFailed {
        /// Slot.
        slot: usize,
        /// Request generation.
        gen: u64,
        /// Message.
        error: String,
    },
}

/// Number of points of the overview waveform.
pub const OVERVIEW_POINTS: usize = 1200;

/// Build the display info for a decoded buffer.
pub fn make_loaded(track: &Track, buffer: Arc<TrackBuffer>) -> LoadedTrack {
    let wave = WaveformData::from_stereo(&buffer.samples, buffer.sample_rate);
    let overview = wave.downsample(OVERVIEW_POINTS);
    LoadedTrack {
        id: track.id,
        title: track.title.clone(),
        artist: track.artist.clone(),
        key: track.key.clone(),
        bpm: track.bpm,
        grid_offset: track.grid_offset,
        duration: buffer.duration(),
        grid: Arc::new(track.beat_grid()),
        wave: Arc::new(wave),
        overview: Arc::new(overview),
        buffer,
    }
}

/// Spawn a loader thread for one request.
pub fn spawn_load(req: LoadRequest, tx: Sender<WorkerMsg>, ctx: eframe::egui::Context) {
    let _ = std::thread::Builder::new()
        .name("cratedeck-loader".into())
        .spawn(move || {
            let LoadRequest {
                deck,
                gen,
                track,
                sample_rate,
                analyze,
                stems,
                save_stems,
                ai_model,
                bpm,
            } = req;
            match core_audio::track::load_track(track.id, &track.path, sample_rate, None) {
                Ok(buf) => {
                    let buf = Arc::new(buf);
                    let info = make_loaded(&track, buf.clone());
                    let _ = tx.send(WorkerMsg::Loaded {
                        deck,
                        gen,
                        info: Box::new(info),
                    });
                    ctx.request_repaint();
                    if analyze {
                        let mono = analysis::downmix_stereo(&buf.samples);
                        let mut result = analysis::analyze_mono(&mono, buf.sample_rate, &bpm);
                        result.loudness_lufs =
                            analysis::loudness::integrated_lufs(&buf.samples, buf.sample_rate);
                        let _ = tx.send(WorkerMsg::Analyzed {
                            track: track.id,
                            result,
                        });
                        ctx.request_repaint();
                    } else if track.loudness.is_none() {
                        // Analysed before Auto-Gain existed: measure loudness now.
                        if let Some(lufs) =
                            analysis::loudness::integrated_lufs(&buf.samples, buf.sample_rate)
                        {
                            let _ = tx.send(WorkerMsg::Loudness {
                                deck,
                                gen,
                                track: track.id,
                                lufs,
                            });
                            ctx.request_repaint();
                        }
                    }
                    if let Some(cancel) = stems {
                        separate_stems(
                            deck, gen, &track, &buf, &cancel, save_stems, ai_model, &tx, &ctx,
                        );
                    }
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::LoadFailed {
                        deck,
                        gen,
                        error: format!("{}: {e}", track.path.display()),
                    });
                    ctx.request_repaint();
                }
            }
        });
}

/// Background analysis with a thread pool that uses at most half the CPU
/// cores, so playback and the GUI always have headroom.
pub struct Analyzer {
    pool: Option<rayon::ThreadPool>,
    tx: Sender<WorkerMsg>,
    queued: HashSet<TrackId>,
    cancel: Arc<AtomicBool>,
    /// Jobs submitted that have not reported back yet.
    pub pending: usize,
}

impl Analyzer {
    /// Create the pool.
    pub fn new(tx: Sender<WorkerMsg>) -> Self {
        let threads = std::thread::available_parallelism()
            .map(|n| (n.get() / 2).max(1))
            .unwrap_or(1);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("cratedeck-analysis-{i}"))
            .build()
            .ok();
        Self {
            pool,
            tx,
            queued: HashSet::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            pending: 0,
        }
    }

    /// Queue a track (duplicates are ignored).
    pub fn queue(
        &mut self,
        id: TrackId,
        path: PathBuf,
        opts: BpmOptions,
        ctx: &eframe::egui::Context,
    ) {
        if !self.queued.insert(id) {
            return;
        }
        self.pending += 1;
        let tx = self.tx.clone();
        let cancel = self.cancel.clone();
        let ctx = ctx.clone();
        let job = move || {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if crate::drives::is_offline(&path) {
                let _ = tx.send(WorkerMsg::AnalysisDeferred { track: id });
                ctx.request_repaint();
                return;
            }
            let msg = match core_audio::track::decode_native(&path, Some(&cancel)) {
                Ok((samples, sr)) => {
                    let loudness = analysis::loudness::integrated_lufs(&samples, sr);
                    let mono = analysis::downmix_stereo(&samples);
                    drop(samples);
                    let mut result = analysis::analyze_mono(&mono, sr, &opts);
                    result.loudness_lufs = loudness;
                    WorkerMsg::Analyzed { track: id, result }
                }
                // The drive went away while reading: try again later.
                Err(_) if crate::drives::is_offline(&path) || !path.exists() => {
                    WorkerMsg::AnalysisDeferred { track: id }
                }
                Err(_) => WorkerMsg::AnalysisFailed { track: id },
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        };
        match &self.pool {
            Some(p) => p.spawn(job),
            None => {
                let _ = std::thread::Builder::new().spawn(job);
            }
        }
    }

    /// A job reported back.
    pub fn finished(&mut self, id: TrackId) {
        if self.queued.remove(&id) {
            self.pending = self.pending.saturating_sub(1);
        }
    }
}

impl Drop for Analyzer {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Import a folder in the background.
pub fn spawn_import(folder: PathBuf, tx: Sender<WorkerMsg>, ctx: eframe::egui::Context) {
    let _ = std::thread::Builder::new()
        .name("cratedeck-import".into())
        .spawn(move || {
            let files = library::scan::find_audio_files(&folder, None);
            let total = files.len();
            let _ = tx.send(WorkerMsg::ImportProgress { done: 0, total });
            let tx2 = tx.clone();
            let ctx2 = ctx.clone();
            let progress = move |done: usize, total: usize| {
                let _ = tx2.send(WorkerMsg::ImportProgress { done, total });
                ctx2.request_repaint();
            };
            let tracks = library::scan::read_tracks(&files, None, &progress);
            let _ = tx.send(WorkerMsg::ImportDone {
                tracks,
                folder: Some(folder),
            });
            ctx.request_repaint();
        });
}

/// Read tags of individual files in the background.
pub fn spawn_scan_files(files: Vec<PathBuf>, tx: Sender<WorkerMsg>, ctx: eframe::egui::Context) {
    let _ = std::thread::Builder::new()
        .name("cratedeck-scan".into())
        .spawn(move || {
            let tracks = library::scan::read_tracks(&files, None, &|_, _| {});
            let _ = tx.send(WorkerMsg::ImportDone {
                tracks,
                folder: None,
            });
            ctx.request_repaint();
        });
}

/// Parse a Rekordbox XML / Traktor NML file in the background.
pub fn spawn_external(path: PathBuf, tx: Sender<WorkerMsg>, ctx: eframe::egui::Context) {
    let _ = std::thread::Builder::new()
        .name("cratedeck-ext-import".into())
        .spawn(move || {
            let r = library::external::parse_file(&path).map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::External(r));
            ctx.request_repaint();
        });
}

/// Watch folders for new audio files.
pub fn watch_folders(
    folders: &[PathBuf],
    tx: Sender<WorkerMsg>,
    ctx: eframe::egui::Context,
) -> Option<notify::RecommendedWatcher> {
    use notify::{EventKind, RecursiveMode, Watcher};
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            let renamed = matches!(
                ev.kind,
                EventKind::Modify(notify::event::ModifyKind::Name(_))
            );
            if renamed || matches!(ev.kind, EventKind::Remove(_)) {
                let _ = tx.send(WorkerMsg::FilesGone);
                ctx.request_repaint();
            }
            if renamed || matches!(ev.kind, EventKind::Create(_)) {
                // A new or renamed folder brings every audio file in it.
                let mut files: Vec<PathBuf> = Vec::new();
                for p in ev.paths {
                    if p.is_dir() {
                        files.extend(library::scan::find_audio_files(&p, None));
                    } else if library::scan::is_audio_file(&p) && p.is_file() {
                        files.push(p);
                    }
                }
                if !files.is_empty() {
                    let _ = tx.send(WorkerMsg::NewFiles(files));
                    ctx.request_repaint();
                }
            }
        }
    })
    .ok()?;
    for f in folders {
        if f.is_dir() {
            if let Err(e) = watcher.watch(f, RecursiveMode::Recursive) {
                tracing::warn!("Ordner kann nicht überwacht werden ({}): {e}", f.display());
            }
        }
    }
    Some(watcher)
}

/// Channel pair for worker messages.
pub fn channel() -> (Sender<WorkerMsg>, Receiver<WorkerMsg>) {
    crossbeam_channel::unbounded()
}

/// Is `p` an existing audio file?
pub fn is_playable(p: &Path) -> bool {
    p.is_file() && library::scan::is_audio_file(p)
}

/// Separate the stems of a decoded track (runs on the loader thread, after
/// the track is already playable) and report progress and result.
#[allow(clippy::too_many_arguments)]
fn separate_stems(
    deck: usize,
    gen: u64,
    track: &Track,
    buf: &TrackBuffer,
    cancel: &AtomicBool,
    save: bool,
    ai_model: Option<&'static crate::ai_stems::ModelInfo>,
    tx: &Sender<WorkerMsg>,
    ctx: &eframe::egui::Context,
) {
    use analysis::stems::{DspSeparator, StemSeparator};
    let track_id = track.id;
    // 1. Pre-computed stems from the disk cache (fast, possibly AI quality).
    if let Some(set) = crate::stems_cache::load(track, buf.sample_rate, buf.frames()) {
        let source = crate::stems_cache::cached_separator(track).unwrap_or_else(|| "Cache".into());
        let stems = Arc::new(core_audio::track::StemBuffers {
            track_id,
            vocals: set.vocals,
            drums: set.drums,
            bass: set.bass,
        });
        let _ = tx.send(WorkerMsg::StemsReady {
            deck,
            gen,
            stems,
            source: format!("{source}, gespeichert"),
        });
        ctx.request_repaint();
        return;
    }
    // 2. Otherwise separate live.
    let last = std::sync::Mutex::new(0.0f32);
    let progress = |p: f32| {
        if let Ok(mut l) = last.lock() {
            if p - *l >= 0.02 || p >= 1.0 {
                *l = p;
                let _ = tx.send(WorkerMsg::StemProgress {
                    deck,
                    gen,
                    progress: p,
                });
                ctx.request_repaint();
            }
        }
    };
    let started = std::time::Instant::now();
    // AI model if requested for live use, otherwise DSP.
    let ai = ai_model.and_then(|m| crate::ai_stems::separator(m).ok());
    let sep: &dyn StemSeparator = match &ai {
        Some(s) => s.as_ref(),
        None => &DspSeparator,
    };
    match sep.separate(&buf.samples, buf.sample_rate, &progress, cancel) {
        Ok(set) => {
            tracing::info!(
                "Stems für Deck {} berechnet in {:.1} s",
                crate::shortcuts::deck_letter(deck),
                started.elapsed().as_secs_f32()
            );
            let stems = Arc::new(core_audio::track::StemBuffers {
                track_id,
                vocals: set.vocals,
                drums: set.drums,
                bass: set.bass,
            });
            let _ = tx.send(WorkerMsg::StemsReady {
                deck,
                gen,
                stems: stems.clone(),
                source: format!("{}, live", sep.name()),
            });
            ctx.request_repaint();
            // Keep the result for next time (the deck already plays them).
            if save && !cancel.load(std::sync::atomic::Ordering::Relaxed) {
                match crate::stems_cache::save(
                    track,
                    &stems.vocals,
                    &stems.drums,
                    &stems.bass,
                    buf.sample_rate,
                    sep.name(),
                ) {
                    Ok(()) => {
                        let _ = tx.send(WorkerMsg::StemsCached {
                            track: track_id,
                            source: sep.name().to_string(),
                        });
                    }
                    Err(e) => tracing::warn!("Stems konnten nicht gespeichert werden: {e}"),
                }
            }
        }
        Err(e) => tracing::info!("Stem-Trennung abgebrochen: {e}"),
    }
}

/// Batch job: compute and store stems for a list of tracks in the
/// background (one track at a time, low impact on playback).
pub struct StemBatch {
    tx: Sender<(Track, Option<&'static crate::ai_stems::ModelInfo>)>,
    cancel: Arc<AtomicBool>,
    /// Tracks queued (including the running one).
    pub queued: Arc<std::sync::atomic::AtomicUsize>,
    /// Progress of the current track (f32 bits, 0..1).
    pub progress: Arc<std::sync::atomic::AtomicU32>,
    /// Separator used for the current track.
    pub engine: Arc<std::sync::Mutex<String>>,
    /// Track being processed (0 = none).
    pub current: Arc<std::sync::atomic::AtomicU64>,
    /// Tracks waiting in the queue.
    pub waiting: Arc<std::sync::Mutex<HashSet<TrackId>>>,
}

impl StemBatch {
    /// Start the worker thread.
    pub fn new(out: Sender<WorkerMsg>, ctx: eframe::egui::Context) -> Self {
        let (tx, rx) =
            crossbeam_channel::unbounded::<(Track, Option<&'static crate::ai_stems::ModelInfo>)>();
        let cancel = Arc::new(AtomicBool::new(false));
        let queued = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let progress = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let engine = Arc::new(std::sync::Mutex::new(String::new()));
        let current = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let waiting = Arc::new(std::sync::Mutex::new(HashSet::new()));
        let (cur_id, w2) = (current.clone(), waiting.clone());
        let (c2, q2, p2, e2) = (
            cancel.clone(),
            queued.clone(),
            progress.clone(),
            engine.clone(),
        );
        let _ = std::thread::Builder::new()
            .name("cratedeck-stem-batch".into())
            .spawn(move || {
                use analysis::stems::{DspSeparator, StemSeparator};
                while let Ok((track, model)) = rx.recv() {
                    if let Ok(mut w) = w2.lock() {
                        w.remove(&track.id);
                    }
                    cur_id.store(track.id, Ordering::Relaxed);
                    if c2.load(Ordering::Relaxed) {
                        q2.store(0, Ordering::Relaxed);
                        while rx.try_recv().is_ok() {}
                        if let Ok(mut w) = w2.lock() {
                            w.clear();
                        }
                        c2.store(false, Ordering::Relaxed);
                        continue;
                    }
                    // AI model if selected and available, otherwise DSP.
                    let ai = model.and_then(|m| match crate::ai_stems::separator(m) {
                        Ok(s) => Some(s),
                        Err(e) => {
                            tracing::warn!("KI-Stems nicht verfügbar, nutze DSP: {e}");
                            None
                        }
                    });
                    let sep: &dyn StemSeparator = match &ai {
                        Some(s) => s.as_ref(),
                        None => &DspSeparator,
                    };
                    if let Ok(mut e) = e2.lock() {
                        *e = sep.name().to_string();
                    }
                    p2.store(0f32.to_bits(), Ordering::Relaxed);
                    // Recompute if only DSP stems exist and an AI model is chosen.
                    let up_to_date = crate::stems_cache::is_cached(&track)
                        && (ai.is_none()
                            || crate::stems_cache::cached_separator(&track).as_deref()
                                == Some(sep.name()));
                    let gone = crate::drives::is_offline(&track.path) || !track.path.exists();
                    if gone {
                        let _ = out.send(WorkerMsg::StemsDeferred { track: track.id });
                    } else if !up_to_date {
                        let ctx2 = ctx.clone();
                        let p3 = p2.clone();
                        let on_progress = move |p: f32| {
                            p3.store(p.to_bits(), Ordering::Relaxed);
                            ctx2.request_repaint();
                        };
                        let result = core_audio::track::decode_native(&track.path, Some(&c2))
                            .map_err(|e| e.to_string())
                            .and_then(|(samples, sr)| {
                                let set = sep.separate(&samples, sr, &on_progress, &c2)?;
                                crate::stems_cache::save(
                                    &track,
                                    &set.vocals,
                                    &set.drums,
                                    &set.bass,
                                    sr,
                                    sep.name(),
                                )
                            });
                        match result {
                            Ok(()) => {
                                let _ = out.send(WorkerMsg::StemsCached {
                                    track: track.id,
                                    source: sep.name().to_string(),
                                });
                            }
                            Err(_) if !track.path.exists() => {
                                let _ = out.send(WorkerMsg::StemsDeferred { track: track.id });
                            }
                            Err(e) => tracing::warn!("Stems für „{}“: {e}", track.title),
                        }
                    } else {
                        let _ = out.send(WorkerMsg::StemsCached {
                            track: track.id,
                            source: crate::stems_cache::cached_separator(&track)
                                .unwrap_or_default(),
                        });
                    }
                    cur_id.store(0, Ordering::Relaxed);
                    let mut cur = q2.load(Ordering::Relaxed);
                    while cur > 0 {
                        match q2.compare_exchange_weak(
                            cur,
                            cur - 1,
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                        ) {
                            Ok(_) => break,
                            Err(x) => cur = x,
                        }
                    }
                    ctx.request_repaint();
                }
            });
        Self {
            tx,
            cancel,
            queued,
            progress,
            engine,
            current,
            waiting,
        }
    }

    /// Queue tracks; `model` = AI model to use (None = DSP).
    pub fn queue(&self, tracks: Vec<Track>, model: Option<&'static crate::ai_stems::ModelInfo>) {
        for t in tracks {
            self.queued.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut w) = self.waiting.lock() {
                w.insert(t.id);
            }
            let _ = self.tx.send((t, model));
        }
    }

    /// Progress (0..1) of the track being processed.
    pub fn current_progress(&self) -> f32 {
        f32::from_bits(self.progress.load(Ordering::Relaxed))
    }

    /// Name of the separator in use.
    pub fn engine_name(&self) -> String {
        self.engine.lock().map(|e| e.clone()).unwrap_or_default()
    }

    /// Cancel all queued jobs.
    pub fn cancel(&self) {
        if self.queued.load(Ordering::Relaxed) > 0 {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Number of tracks still to do.
    pub fn pending(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }
}

/// Find the vocal regions of tracks from their cached vocal stems (one
/// background thread, one track after the other).
pub fn spawn_vocals(tracks: Vec<Track>, tx: Sender<WorkerMsg>, ctx: eframe::egui::Context) {
    if tracks.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("cratedeck-vocals".into())
        .spawn(move || {
            for t in tracks {
                let regions =
                    core_audio::track::decode_native(&crate::stems_cache::vocals_path(&t), None)
                        .ok()
                        .map(|(s, sr)| {
                            analysis::vocals::regions(&analysis::downmix_stereo(&s), sr)
                        });
                if tx
                    .send(WorkerMsg::Vocals {
                        track: t.id,
                        regions,
                    })
                    .is_err()
                {
                    return;
                }
                ctx.request_repaint();
            }
        });
}
