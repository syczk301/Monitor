use super::*;
use rusqlite::{Connection, params};
pub fn iou(a: [f32; 4], b: [f32; 4]) -> f32 {
    let area = |a: [f32; 4]| (a[2] - a[0]).max(0.) * (a[3] - a[1]).max(0.);
    let overlap = area([
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]);
    overlap / (area(a) + area(b) - overlap).max(0.000001)
}
fn crop(img: &RgbImage, r: [f32; 4]) -> Result<Vec<u8>> {
    let x = ((r[0] * img.width() as f32) as u32).min(img.width() - 1);
    let y = ((r[1] * img.height() as f32) as u32).min(img.height() - 1);
    let w = (r[2] * img.width() as f32).ceil() as u32 - x;
    let h = (r[3] * img.height() as f32).ceil() as u32 - y;
    let pic = imageops::crop_imm(img, x, y, w.max(1), h.max(1)).to_image();
    let scale = (120.0 / pic.width() as f32)
        .min(192.0 / pic.height() as f32)
        .min(1.0);
    let thumb = imageops::thumbnail(
        &pic,
        ((pic.width() as f32 * scale).round() as u32).max(1),
        ((pic.height() as f32 * scale).round() as u32).max(1),
    );
    let mut photo = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut photo, 82).encode_image(&thumb)?;
    Ok(photo)
}
// The tracking threshold is deliberately lower than the persistence threshold:
// an occlusion may extend a confirmed visit but must not create one.
const MIN_SCORE: f32 = 0.70;
const WINDOW_MS: i64 = 2000;
const REQUIRED_SPAN_MS: i64 = 1000;
#[derive(Default)]
struct Evidence(std::collections::VecDeque<(i64, f32)>);
impl Evidence {
    fn observe(&mut self, now: i64, score: f32) -> Option<(i64, f32)> {
        if !score.is_finite() || !(0.0..=1.0).contains(&score) {
            return None;
        }
        if self.0.back().is_some_and(|(t, _)| now <= *t) {
            return None;
        }
        while self.0.front().is_some_and(|(t, _)| now - *t > WINDOW_MS) || self.0.len() >= 64 {
            self.0.pop_front();
        }
        self.0.push_back((now, score));
        if score < MIN_SCORE {
            return None;
        }
        let strong = self.0.iter().filter(|(_, s)| *s >= MIN_SCORE);
        let count = strong.clone().count();
        if count < 4 || 4 * count < 3 * self.0.len() {
            return None;
        }
        let first = strong.clone().next()?.0;
        if now - first < REQUIRED_SPAN_MS {
            return None;
        }
        Some((first, strong.map(|(_, s)| *s).fold(0f32, f32::max)))
    }
}
struct Track {
    evidence: Evidence,
    person: Person,
    first: i64,
    last: i64,
    present: i64,
    segment: i64,
    saved: i64,
    peak: f32,
    clip: String,
    offset: f64,
    velocity: [f32; 4],
    deleted: bool,
}
impl Track {
    fn save_segment(&self, db: &Connection) -> Result<()> {
        if !self.clip.is_empty() && !self.deleted {
            db.execute(
                "INSERT INTO event_clips(event,clip,offset,started,last)
                SELECT id,?2,?3,?4,?5 FROM events WHERE id=?1
                ON CONFLICT(event,clip) DO UPDATE SET last=excluded.last",
                params![
                    self.person.id,
                    self.clip,
                    self.offset,
                    self.segment,
                    self.last
                ],
            )?;
        }
        Ok(())
    }
}
const ABSENT_MS: i64 = 4000;
const UNVERIFIED_MS: i64 = 25000;
#[derive(Default)]
pub struct Tracks(Vec<Track>);
impl Tracks {
    #[cfg(test)]
    pub fn step(
        &mut self,
        db: &Connection,
        h: &Header,
        dets: Vec<Person>,
        img: &RgbImage,
    ) -> Result<Vec<Person>> {
        self.observe(db, h, dets.clone(), &dets, img)
    }
    pub fn observe(
        &mut self,
        db: &Connection,
        h: &Header,
        dets: Vec<Person>,
        raw: &[Person],
        img: &RgbImage,
    ) -> Result<Vec<Person>> {
        let now = h.time;
        let clip = clip_id(&h.clip);
        self.0.retain(|tr| {
            now >= tr.last
                && if tr.person.id == 0 {
                    tr.clip == clip && now - tr.last <= 750
                } else {
                    now - tr.present < ABSENT_MS && now - tr.last < UNVERIFIED_MS
                }
        });
        let mut used = vec![false; dets.len()];
        let mut matched = vec![false; self.0.len()];
        // Associate strong boxes first, then recover existing tracks from weak detections.
        for strong in [true, false] {
            let mut pairs = vec![];
            for (i, tr) in self.0.iter().enumerate() {
                if matched[i] || (!strong && tr.person.id == 0) {
                    continue;
                }
                let dt = (now - tr.last).min(400) as f32;
                let predicted = std::array::from_fn(|k| tr.person.rect[k] + dt * tr.velocity[k]);
                for (j, d) in dets.iter().enumerate() {
                    if (d.score >= 0.45) != strong {
                        continue;
                    }
                    let overlap = iou(predicted, d.rect).max(iou(tr.person.rect, d.rect));
                    if overlap >= if strong { 0.23 } else { 0.4 } {
                        pairs.push((overlap, i, j));
                    }
                }
            }
            pairs.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
            for (_, i, j) in pairs {
                if used[j] || matched[i] {
                    continue;
                }
                matched[i] = true;
                used[j] = true;
                let tr = &mut self.0[i];
                let d = dets[j];
                let dt = (now - tr.last).max(1) as f32;
                tr.velocity = std::array::from_fn(|k| {
                    0.5 * tr.velocity[k] + 0.5 * (d.rect[k] - tr.person.rect[k]) / dt
                });
                tr.person = Person {
                    id: tr.person.id,
                    ..d
                };
                let changed = tr.clip != clip;
                if changed {
                    tr.save_segment(db)?;
                    (tr.clip, tr.offset) = recording(&h.clip, now);
                    tr.segment = now;
                }
                tr.present = now;
                tr.last = now;
                tr.peak = tr.peak.max(d.score);
                if tr.person.id == 0 {
                    let Some((first, peak)) = tr.evidence.observe(now, d.score) else {
                        continue;
                    };
                    tr.offset += (first - tr.first) as f64 / 1000.;
                    tr.first = first;
                    tr.segment = first;
                    tr.peak = peak;
                    tr.evidence.0.clear();
                    let photo = if h.snapshots {
                        crop(img, d.rect)?
                    } else {
                        vec![]
                    };
                    db.execute("INSERT INTO events(start,last,score,clip,offset,photo) VALUES(?,?,?,?,?,?)",params![tr.first,now,tr.peak,tr.clip,tr.offset,photo])?;
                    tr.person.id = db.last_insert_rowid();
                    tr.save_segment(db)?;
                    tr.saved = now;
                } else if !tr.deleted && (changed || now - tr.saved >= 500) {
                    tr.deleted = db.execute(
                        "UPDATE events SET last=?1,score=?2,
                        offset=CASE WHEN clip='' THEN ?4 ELSE offset END,
                        clip=CASE WHEN clip='' THEN ?5 ELSE clip END WHERE id=?3",
                        params![now, tr.peak, tr.person.id, tr.offset, tr.clip],
                    )? == 0;
                    tr.save_segment(db)?;
                    tr.saved = now;
                }
            }
        }
        // Only bridge an existing visit. Unverified boxes never create data or
        // refresh a visible overlay. A box assigned to another person cannot hold it.
        for d in raw
            .iter()
            .filter(|d| d.score >= 0.55 && !dets.iter().any(|v| iou(d.rect, v.rect) > 0.5))
        {
            if let Some((_, tr)) = self
                .0
                .iter_mut()
                .enumerate()
                .filter(|(i, t)| {
                    !matched[*i] && t.person.id != 0 && iou(t.person.rect, d.rect) >= 0.3
                })
                .max_by(|(_, a), (_, b)| {
                    iou(a.person.rect, d.rect).total_cmp(&iou(b.person.rect, d.rect))
                })
            {
                tr.present = now;
            }
        }
        for (j, d) in dets.iter().enumerate() {
            if !used[j] && d.score >= 0.45 {
                let (clip, offset) = recording(&h.clip, now);
                let mut evidence = Evidence::default();
                evidence.observe(now, d.score);
                self.0.push(Track {
                    evidence,
                    person: *d,
                    first: now,
                    last: now,
                    present: now,
                    segment: now,
                    saved: 0,
                    peak: d.score,
                    clip,
                    offset,
                    velocity: [0.; 4],
                    deleted: false,
                });
            }
        }
        Ok(self
            .0
            .iter()
            .filter(|tr| !tr.deleted && tr.person.id != 0 && now - tr.last < 400)
            .map(|tr| Person {
                observed: tr.last == now,
                ..tr.person
            })
            .collect())
    }
}
fn clip_id(file: &str) -> String {
    let path = Path::new(file);
    let Some((day, name)) = path
        .parent()
        .and_then(Path::file_name)
        .zip(path.file_name())
    else {
        return Default::default();
    };
    format!(
        "active:{}/{}",
        day.to_string_lossy(),
        name.to_string_lossy().replace(".partial.mp4", ".mp4")
    )
}
fn recording(file: &str, now: i64) -> (String, f64) {
    let path = Path::new(file);
    let created = path
        .metadata()
        .ok()
        .and_then(|m| m.created().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(now);
    (clip_id(file), (now - created).max(0) as f64 / 1000.)
}
