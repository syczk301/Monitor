use super::*;
use rusqlite::{Connection, params};
use std::collections::{HashMap, HashSet};
const DIM: usize = 512;
const MIN_SIM: f32 = 0.82;
const GAP: f32 = 0.045;
type Feature = [f32; DIM];

fn unit(mut v: Feature) -> Result<Feature> {
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    ensure!(len.is_finite() && len > 1e-6, "bad embedding");
    for x in &mut v {
        *x /= len;
    }
    Ok(v)
}
fn dot(a: &Feature, b: &Feature) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x * y)
        .sum::<f32>()
        .clamp(-1., 1.)
}
fn embed(model: &mut Session, img: &RgbImage, r: [f32; 4]) -> Result<Feature> {
    let x = (r[0] * img.width() as f32) as u32;
    let y = (r[1] * img.height() as f32) as u32;
    let w = (r[2] * img.width() as f32).ceil() as u32 - x;
    let h = (r[3] * img.height() as f32).ceil() as u32 - y;
    ensure!(w > 0 && h > 0);
    let crop = imageops::crop_imm(img, x, y, w, h).to_image();
    let crop = imageops::resize(&crop, 128, 256, imageops::FilterType::Triangle);
    let mut v = vec![0f32; 3 * 256 * 128];
    for (i, pix) in crop.pixels().enumerate() {
        for c in 0..3 {
            v[c * 256 * 128 + i] =
                (pix[c] as f32 / 255. - [0.485, 0.456, 0.406][c]) / [0.229, 0.224, 0.225][c];
        }
    }
    let out = model.run(ort::inputs![Tensor::from_array(([1, 3, 256, 128], v))?])?;
    let (_, data) = out[0].try_extract_tensor::<f32>()?;
    unit(data.try_into()?)
}

// One descriptor per event. A profile number is the first event's non-reused row id.
// Deleting a visit drops its feature without invalidating subsequent visits.
fn associate(
    db: &Connection,
    event: i64,
    now: i64,
    feature: &Feature,
    occupied: &HashSet<i64>,
) -> Result<i64> {
    use rusqlite::OptionalExtension;
    let Some(start): Option<i64> = db
        .query_row("SELECT start FROM events WHERE id=?", [event], |r| r.get(0))
        .optional()?
    else {
        return Ok(0);
    };
    let mut scores: HashMap<i64, (f32, f32)> = HashMap::new();
    let mut blocked = occupied.clone();
    let mut q=db.prepare("SELECT r.profile,e.last,r.feature FROM reid_v1 r JOIN events e ON e.id=r.event WHERE e.last>=? ORDER BY r.event")?;
    let mut rows = q.query([now - 7 * 86400000])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        if row.get::<_, i64>(1)? >= start {
            blocked.insert(id);
            continue;
        }
        let bytes = row.get_ref(2)?.as_blob()?;
        if bytes.len() != DIM * 4 {
            continue;
        }
        let other = std::array::from_fn(|i| {
            f32::from_le_bytes([
                bytes[i * 4],
                bytes[i * 4 + 1],
                bytes[i * 4 + 2],
                bytes[i * 4 + 3],
            ])
        });
        let score = dot(feature, &other);
        if !score.is_finite() {
            continue;
        }
        // Retain an anchor to limit chaining through successive weak matches.
        let pair = scores.entry(id).or_insert((score, score));
        pair.1 = pair.1.max(score);
    }
    drop(rows);
    drop(q);
    let mut ranked: Vec<_> = scores
        .into_iter()
        .map(|(id, (first, best))| (id, first, 0.3 * first + 0.7 * best))
        .collect();
    ranked.sort_unstable_by(|a, b| b.2.total_cmp(&a.2));
    let (id, score) = match ranked.first().copied() {
        Some((id, anchor, sim))
            if sim >= MIN_SIM
                && anchor >= 0.70
                && !blocked.contains(&id)
                && ranked.get(1).is_none_or(|r| sim - r.2 >= GAP) =>
        {
            (id, sim)
        }
        _ => (event, 0.),
    };
    let bytes: Vec<u8> = feature.iter().flat_map(|v| v.to_le_bytes()).collect();
    db.execute(
        "INSERT OR IGNORE INTO reid_v1(event,profile,similarity,feature) SELECT ?1,?2,?3,?4 WHERE EXISTS(SELECT 1 FROM events WHERE id=?1)",
        params![event, id, score, bytes],
    )?;
    Ok(id)
}

#[derive(Default)]
struct Sample {
    last: i64,
    samples: Vec<Feature>,
    profile: i64,
}
pub(super) struct Matcher {
    net: Session,
    pub engine: &'static str,
    pending: HashMap<i64, Sample>,
}
impl Matcher {
    pub fn new(net: Session, engine: &'static str) -> Self {
        Self {
            net,
            engine,
            pending: HashMap::new(),
        }
    }
    pub fn set_profile(&mut self, id: i64, profile: i64) {
        if let Some(s) = self.pending.get_mut(&id) {
            s.profile = profile;
        }
    }
    pub fn update(
        &mut self,
        db: &Connection,
        now: i64,
        img: &RgbImage,
        people: &mut [Person],
    ) -> Result<()> {
        use rusqlite::OptionalExtension;
        self.pending.retain(|_, s| now - s.last < 2000);
        let mut taken = HashSet::new();
        for p in people.iter_mut() {
            if let std::collections::hash_map::Entry::Vacant(e) = self.pending.entry(p.id) {
                let profile = db
                    .query_row("SELECT profile FROM reid_v1 WHERE event=?", [p.id], |r| {
                        r.get(0)
                    })
                    .optional()?
                    .unwrap_or_default();
                e.insert(Sample {
                    profile,
                    ..Sample::default()
                });
            }
            let s = self.pending.get_mut(&p.id).context("track")?;
            if s.profile > 0 {
                p.profile = s.profile;
                taken.insert(s.profile);
                s.last = now;
            }
        }
        let mut budget = 2;
        for i in 0..people.len() {
            let p = people[i];
            let s = self.pending.get_mut(&p.id).context("track")?;
            if p.profile != 0 || p.score < 0.52 || now - s.last < 165 || budget == 0 {
                continue;
            }
            let [x, y, r, b] = p.rect;
            if (b - y) * (img.height() as f32) < 56.
                || (r - x) * (img.width() as f32) < 22.
                || people
                    .iter()
                    .any(|v| v.id != p.id && tracker::iou(v.rect, p.rect) > 0.35)
            {
                continue;
            }
            // Lost boxes may be painted briefly by the UI. Never embed a stale box.
            if !p.observed {
                continue;
            }
            let v = embed(&mut self.net, img, p.rect)?;
            s.last = now;
            budget -= 1;
            if s.samples.iter().any(|prev| dot(prev, &v) < 0.68) {
                s.samples.clear();
            }
            s.samples.push(v);
            if s.samples.len() >= 3 {
                let mean = unit(std::array::from_fn(|k| {
                    s.samples.iter().map(|v| v[k]).sum()
                }))?;
                s.profile = associate(db, p.id, now, &mean, &taken)?;
                taken.insert(s.profile);
                people[i].profile = s.profile;
                s.samples.clear();
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn vec2(a: f32, b: f32) -> Feature {
        let mut f = [0.; DIM];
        f[0] = a;
        f[1] = b;
        unit(f).unwrap()
    }
    fn event(db: &Connection, now: i64) -> Result<i64> {
        db.execute(
            "INSERT INTO events(start,last,score,clip,offset,photo) VALUES(?,?,0.93,'demo',1,X'')",
            [now, now + 250],
        )?;
        Ok(db.last_insert_rowid())
    }
    #[test]
    fn across_days_restarts_and_cleanup() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("events.db");
        let now = chrono::Utc::now().timestamp_millis();
        let db = database(&path)?;
        let first = event(&db, now)?;
        assert_eq!(
            associate(&db, first, now, &vec2(1., 0.), &HashSet::new())?,
            first
        );
        drop(db);
        let db = database(&path)?;
        let later = now + 86400000;
        let next = event(&db, later)?;
        assert_eq!(
            associate(&db, next, later, &vec2(1., 0.18), &HashSet::new())?,
            first
        );
        let (count, all) = browse(&path, &today(0), 0, Some(first))?;
        assert_eq!(count, 2);
        assert_eq!(all[0].visits, 2);
        assert!(all[0].similarity > 0.9);
        purge(&db, later + 7 * 86400000)?;
        assert_eq!(browse(&path, &today(0), 0, Some(first))?.0, 1);
        purge(&db, later + 8 * 86400000)?;
        assert_eq!(browse(&path, &today(0), 0, Some(first))?.0, 0);
        Ok(())
    }
    #[test]
    fn simultaneous_lookalikes_and_ambiguous_return_stay_separate() -> Result<()> {
        let db = database(Path::new(":memory:"))?;
        let mut occupied = HashSet::new();
        let f = vec2(1., 0.);
        for t in [1000, 1100, 2100] {
            let e = event(&db, t)?;
            assert_eq!(associate(&db, e, t, &f, &occupied)?, e);
            if t == 1000 {
                occupied.insert(e);
            } else {
                occupied.clear();
            }
        }
        Ok(())
    }
    #[test]
    fn rejects_weak_or_overlapping_matches() -> Result<()> {
        let db = database(Path::new(":memory:"))?;
        for (t, f) in [
            (1000, vec2(1., 0.)),
            (1050, vec2(1., 0.)),
            (8000, vec2(0., 1.)),
        ] {
            let e = event(&db, t)?;
            assert_eq!(associate(&db, e, t, &f, &HashSet::new())?, e);
        }
        assert!(unit([0.; DIM]).is_err());
        Ok(())
    }
}
