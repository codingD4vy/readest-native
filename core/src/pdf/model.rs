//! Device-local PP-DocLayoutV4 weights. Saved reflows never depend on this directory.
use crate::{Result, library::lock};
use aws_lc_rs::digest::{Context, SHA256};
use ort::{session::Session, value::Tensor};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};

const URL: &str = "https://huggingface.co/PaddlePaddle/PP-DocLayoutV4_onnx/resolve/beb3488e0d7f3a3610d5dc9c2277de8fbdf40d1c/inference.onnx";
const HASH: &str = "47e158c877ba082674a00463e01a52aa84917f3ba5a2c77731688c85eb4b6e75";
pub const BYTES: u64 = 136_832_715;
const MISSING: &str = "Download High Accuracy in Mods → PDF Reflow to prepare more pages.";
static PATH: OnceLock<PathBuf> = OnceLock::new();
static CHANGE: Mutex<()> = Mutex::new(());

// Share one CPU session across a reader and a concurrent preparation. Release
// the weights when the last active reflow closes, or on explicit removal.
type Shared = Mutex<Option<(Session, Instant)>>;

// One weak timer per live group of readers. Sleeping must not hold a model,
// block inference or keep a closed book alive.
fn shared_session() -> Arc<Shared> {
    let mut active = lock(&ACTIVE);
    if let Some(shared) = active.upgrade() {
        return shared;
    }
    let shared = Arc::new(Mutex::new(None));
    *active = Arc::downgrade(&shared);
    let weak = active.clone();
    const IDLE: Duration = Duration::from_secs(60);
    let _ = std::thread::Builder::new()
        .name("reflow-idle".into())
        .spawn(move || {
            let mut wait = IDLE;
            loop {
                std::thread::sleep(wait);
                let Some(shared) = weak.upgrade() else { break };
                let mut slot = lock(&shared);
                wait = IDLE;
                if let Some((_, last)) = slot.as_ref() {
                    if let Some(remaining) = IDLE.checked_sub(last.elapsed()) {
                        wait = remaining;
                    } else {
                        *slot = None;
                    }
                }
            }
        });
    shared
}
static ACTIVE: Mutex<Weak<Shared>> = Mutex::new(Weak::new());

pub fn configure(dir: &Path) {
    PATH.get_or_init(|| dir.join("Models").join("PP-DocLayoutV4.onnx"));
}
fn path() -> Result<&'static Path> {
    PATH.get()
        .map(PathBuf::as_path)
        .ok_or_else(|| MISSING.into())
}
pub fn installed() -> bool {
    path().is_ok_and(|p| p.metadata().is_ok_and(|m| m.is_file() && m.len() == BYTES))
}

pub fn remove() -> Result<()> {
    let _guard = lock(&CHANGE);
    if let Some(shared) = lock(&ACTIVE).upgrade() {
        *lock(&shared) = None;
    }
    match fs::remove_file(path()?) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r.map_err(|e| e.to_string()),
    }
}

fn verified(
    mut input: impl Read,
    mut out: impl Write,
    mut proceed: impl FnMut(u64) -> bool,
) -> Result<()> {
    let mut hash = Context::new(&SHA256);
    let mut buffer = vec![0; 64 * 1024];
    let mut total = 0;
    loop {
        if !proceed(total) {
            return Err("Download cancelled.".into());
        }
        let n = input.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > BYTES {
            return Err("Unexpected model size.".into());
        }
        hash.update(&buffer[..n]);
        out.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
    }
    let actual: String = hash
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if total != BYTES || actual != HASH {
        return Err("High Accuracy file failed verification. Download the model again.".into());
    }
    Ok(())
}

pub fn download(proceed: impl FnMut(u64) -> bool) -> Result<()> {
    let _guard = lock(&CHANGE);
    let file = path()?;
    fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    let temp = file.with_extension("part");
    let mut answer = crate::web::agent(false)
        .get(URL)
        .call()
        .map_err(|e| e.to_string())?;
    if answer.status() != 200 {
        return Err(format!("Model download failed ({})", answer.status()));
    }
    let result = (|| {
        let mut out = fs::File::create(&temp).map_err(|e| e.to_string())?;
        verified(answer.body_mut().as_reader(), &mut out, proceed)?;
        out.sync_all().map_err(|e| e.to_string())?;
        drop(out);
        fs::rename(&temp, file).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn session() -> Result<Session> {
    let model = path()?;
    verified(
        fs::File::open(model).map_err(|_| MISSING.to_owned())?,
        std::io::sink(),
        |_| true,
    )?;
    // ONNX Runtime permits one environment per process. A model session
    // has a shorter lifetime and must be recreatable for the next book.
    static ENV: OnceLock<Result<ort::environment::Environment>> = OnceLock::new();
    let env = ENV
        .get_or_init(|| {
            // Resolve only the app's runtime. No executable code is fetched with the model.
            #[cfg(target_os = "android")]
            let runtime = PathBuf::from("libonnxruntime.so");
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            let runtime = std::env::current_exe()
                .map_err(|e| e.to_string())?
                .with_file_name(if cfg!(target_os = "macos") {
                    "libonnxruntime.dylib"
                } else if cfg!(windows) {
                    "onnxruntime.dll"
                } else {
                    "libonnxruntime.so"
                });
            #[cfg(not(target_os = "ios"))]
            let builder = ort::init_from(runtime)
                .map_err(|e| format!("Could not load the bundled ONNX Runtime. {e}"))?;
            // Microsoft's iOS framework is a static archive linked into Readest.
            #[cfg(target_os = "ios")]
            let builder = ort::init();
            builder.build().map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)?;
    Session::builder(env)
        .map_err(|e| e.to_string())?
        // Auto selection enables CoreML even with the CPU allocator configured.
        // This graph uses much less memory through the same CPU path as Android.
        .with_auto_device(ort::session::builder::AutoDevicePolicy::PreferCPU)
        .map_err(|e| e.to_string())?
        .with_intra_threads(3)
        .map_err(|e| e.to_string())?
        .with_inter_threads(1)
        .map_err(|e| e.to_string())?
        .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])
        .map_err(|e| e.to_string())?
        .commit_from_file(model)
        .map_err(|e| e.to_string())
}

#[derive(Default)]
pub(super) struct Detector(Option<Arc<Shared>>);

impl Detector {
    pub(super) fn detect(&mut self, image: &crate::section::Image) -> Result<Vec<[f32; 10]>> {
        if !installed() {
            return Err(MISSING.into());
        }
        let shared = self.0.get_or_insert_with(shared_session);
        let mut state = lock(shared);
        if state.is_none() {
            *state = Some((session()?, Instant::now()));
        }
        let (session, last) = state.as_mut().unwrap();
        *last = Instant::now();
        const N: usize = 800 * 800;
        let source = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
            image.width,
            image.height,
            &image.pixels[..],
        )
        .ok_or("Invalid PDF image")?;
        let small =
            image::imageops::resize(&source, 800, 800, image::imageops::FilterType::Triangle);
        let mut tensor = vec![0f32; 3 * N];
        for (i, p) in small.pixels().enumerate() {
            for c in 0..3 {
                tensor[c * N + i] = (p[c] as f32 + 255. - p[3] as f32) / 255.;
            }
        }
        let ratio = vec![800. / image.height as f32, 800. / image.width as f32];
        let output = session.run(ort::inputs!{
            "im_shape" => Tensor::from_array(([1,2],vec![800f32,800.])).map_err(|e|e.to_string())?,
            "image" => Tensor::from_array(([1,3,800,800],tensor)).map_err(|e|e.to_string())?,
            "scale_factor" => Tensor::from_array(([1,2],ratio)).map_err(|e|e.to_string())?
        }).map_err(|e|e.to_string())?;
        let (shape, data) = output
            .get("fetch_name_0")
            .ok_or("Missing layout output")?
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        if shape.len() != 2
            || shape[1] != 10
            || data.len() > 5120
            || !data.iter().all(|v| v.is_finite())
        {
            return Err("Invalid layout output".into());
        }
        Ok(data
            .chunks_exact(10)
            .map(|row| row.try_into().unwrap())
            .collect())
    }
}

// Exercise the actual downloader, verifier and CPU graph in the simulator job.
#[cfg(all(target_os = "ios", target_abi = "sim"))]
pub fn check_simulator() -> Result<()> {
    if !installed() {
        download(|_| true)?;
    }
    Detector::default().detect(&crate::section::Image {
        width: 800,
        height: 800,
        opaque: true,
        pixels: vec![255; 800 * 800 * 4],
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_truncated_and_cancelled_model_files() {
        assert!(verified(&b"truncated"[..], std::io::sink(), |_| true).is_err());
        assert!(
            verified(&b""[..], std::io::sink(), |_| false)
                .unwrap_err()
                .contains("cancelled")
        );
    }
}
