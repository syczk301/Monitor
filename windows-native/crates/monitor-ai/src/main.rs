use anyhow::{Context, Result, ensure};
use image::{RgbImage, imageops};
use monitor_ai::*;
use ort::{execution_providers::DirectMLExecutionProvider, session::Session, value::Tensor};
use std::{
    io::{self, BufRead, Read, Write},
    path::Path,
    time::Instant,
};
mod face;
mod pose;
mod reid;
mod tracker;
const N: usize = 416;
fn decode(bytes: &[u8]) -> Result<RgbImage> {
    decode_scaled(bytes, N as u16)
}
fn decode_scaled(bytes: &[u8], edge: u16) -> Result<RgbImage> {
    let mut d = jpeg_decoder::Decoder::new(bytes);
    d.read_info()?;
    let info = d.info().context("JPEG header")?;
    ensure!(
        info.width <= 8192
            && info.height <= 8192
            && info.pixel_format == jpeg_decoder::PixelFormat::RGB24,
        "invalid MJPEG"
    );
    let (w, h) = d.scale(edge, edge)?;
    RgbImage::from_raw(w as u32, h as u32, d.decode()?).context("JPEG data")
}
fn detect(session: &mut Session, img: &RgbImage) -> Result<Vec<Person>> {
    let ratio = N as f32 / img.width().max(img.height()) as f32;
    let w = (img.width() as f32 * ratio).round().max(1.) as u32;
    let h = (img.height() as f32 * ratio).round().max(1.) as u32;
    let small = imageops::resize(img, w, h, imageops::FilterType::Triangle);
    let mut input = vec![114f32; 3 * N * N];
    for (x, y, p) in small.enumerate_pixels() {
        let i = y as usize * N + x as usize;
        for c in 0..3 {
            input[c * N * N + i] = p[2 - c] as f32;
        }
    }
    let out = session.run(ort::inputs![Tensor::from_array(([1, 3, N, N], input))?])?;
    let (_, v) = out[0].try_extract_tensor::<f32>()?;
    ensure!(
        v.len() == 3549 * 85,
        "unexpected YOLOX dimensions {}",
        v.len()
    );
    let mut candidates = vec![];
    let mut rows = v.chunks_exact(85);
    for stride in [8, 16, 32] {
        let side = N / stride;
        for j in 0..side * side {
            let r = rows.next().context("grid")?;
            let score = r[4] * r[5];
            if !score.is_finite() || score < 0.18 {
                continue;
            }
            let x = (r[0] + (j % side) as f32) * stride as f32;
            let y = (r[1] + (j / side) as f32) * stride as f32;
            let dx = r[2].exp() * stride as f32 / 2.;
            let dy = r[3].exp() * stride as f32 / 2.;
            let rect = [
                (x - dx) / w as f32,
                (y - dy) / h as f32,
                (x + dx) / w as f32,
                (y + dy) / h as f32,
            ]
            .map(|n| n.clamp(0., 1.));
            if rect[2] > rect[0] && rect[3] > rect[1] {
                candidates.push(Person {
                    id: 0,
                    profile: 0,
                    observed: false,
                    rect,
                    score,
                });
            }
        }
    }
    candidates.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Person> = vec![];
    for p in candidates {
        if kept.iter().all(|b| tracker::iou(b.rect, p.rect) < 0.5) {
            kept.push(p);
        }
        if kept.len() == 64 {
            break;
        }
    }
    Ok(kept)
}
fn run() -> Result<()> {
    let dir = std::env::current_exe()?
        .parent()
        .context("exe")?
        .to_path_buf();
    let db_path = std::env::args_os().nth(1).context("db")?;
    let db = database(Path::new(&db_path))?;
    let dll = dir.join("onnxruntime.dll");
    ensure!(dll.is_file(), "未找到 onnxruntime.dll");
    ort::init_from(dll.display()).commit()?;
    let load = |gpu: bool, file: &str| -> Result<Session> {
        let mut s = Session::builder()?
            .with_intra_threads(2)?
            .with_inter_threads(1)?
            .with_memory_pattern(false)?
            .with_parallel_execution(false)?;
        if gpu {
            s = s.with_execution_providers([DirectMLExecutionProvider::default()
                .build()
                .error_on_failure()])?;
        }
        Ok(s.commit_from_file(dir.join(file))?)
    };
    let (mut model, engine) = match load(true, "yolox_tiny.onnx") {
        Ok(m) => (m, "DirectML"),
        Err(e) => {
            eprintln!("{e:#}");
            (load(false, "yolox_tiny.onnx")?, "CPU")
        }
    };
    let mut pose = load(true, "pose.onnx")
        .map(|s| pose::Gate::new(s, "DirectML"))
        .or_else(|_| load(false, "pose.onnx").map(|s| pose::Gate::new(s, "CPU")))?;
    let mut reader = io::stdin().lock();
    let mut tracks = tracker::Tracks::default();
    let mut previous = None;
    let mut matcher = None;
    let mut faces = None;
    let mut face_retry = 0;
    let mut retry = 0;
    let mut clean = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let header: Header = serde_json::from_str(&line)?;
        ensure!(header.len <= 16 * 1024 * 1024, "frame too large");
        let mut buf = vec![0; header.len];
        reader.read_exact(&mut buf)?;
        if header.time - clean >= 3600000 {
            purge(&db, header.time)?;
            clean = header.time;
        }
        let t = Instant::now();
        let img = match decode(&buf) {
            Ok(i) => i,
            Err(e) => {
                send(State {
                    error: e.to_string(),
                    ..State::default()
                })?;
                continue;
            }
        };
        if previous
            .replace((header.reid, header.snapshots, header.face))
            .is_some_and(|v| v != (header.reid, header.snapshots, header.face))
        {
            tracks = tracker::Tracks::default();
        }
        let boxes = detect(&mut model, &img)?;
        let head_check = if header.face && header.reid && header.snapshots {
            faces.as_mut()
        } else {
            None
        };
        let verified = pose.filter(&img, boxes.clone(), header.time, head_check)?;
        let mut people = tracks.observe(&db, &header, verified, &boxes, &img)?;
        let mut reid = String::new();
        if header.reid && header.snapshots {
            if matcher.is_none() && header.time >= retry {
                let loaded = load(true, "reid.onnx")
                    .map(|s| (s, "DirectML"))
                    .or_else(|_| load(false, "reid.onnx").map(|s| (s, "CPU")));
                if let Ok((session, name)) = loaded {
                    matcher = Some(reid::Matcher::new(session, name));
                }
                retry = header.time + 15000;
            }
            reid = "不可用".into();
            if let Some(m) = matcher.as_mut() {
                match m.update(&db, header.time, &img, &mut people) {
                    Ok(()) => reid = m.engine.into(),
                    Err(e) => {
                        eprintln!("ReID {e:#}");
                        matcher = None;
                        retry = header.time + 15000;
                    }
                }
            }
        } else {
            matcher = None;
            retry = 0;
        }

        let mut face = String::new();
        if header.face && header.reid && header.snapshots {
            if faces.is_none() && header.time >= face_retry {
                let create = |gpu: bool| -> Result<face::Faces> {
                    Ok(face::Faces::new(
                        load(gpu, "face_detection_yunet_2023mar.onnx")?,
                        load(gpu, "face_recognition_sface_2021dec.onnx")?,
                        if gpu { "DirectML" } else { "CPU" },
                    ))
                };
                faces = create(true).or_else(|_| create(false)).ok();
                face_retry = header.time + 15000;
            }
            face = "不可用".into();
            if let (Some(f), Some(m)) = (faces.as_mut(), matcher.as_mut()) {
                match f.update(&db, header.time, &buf, &mut people, m) {
                    Ok(()) => face = f.engine.to_string(),
                    Err(e) => {
                        eprintln!("face error {e:#}");
                        face = "提取失败".into();
                    }
                }
            }
        } else {
            faces = None;
            face_retry = 0;
        }
        let names = profiles::live(&db, &mut people)?;
        if let Some(m) = matcher.as_mut() {
            for person in &people {
                if person.profile > 0 {
                    m.set_profile(person.id, person.profile);
                }
            }
        }
        send(State {
            names,
            pose: pose.engine.to_string(),
            people,
            face,
            reid,
            ms: t.elapsed().as_secs_f32() * 1000.,
            engine: engine.to_string(),
            ..State::default()
        })?;
    }
}
fn send(s: State) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &s)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        let _ = send(State {
            error: format!("{e:#}"),
            ..State::default()
        });
    }
}

#[cfg(test)]
mod tests;
