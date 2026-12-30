use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
type Vector = [f32; 128];
const SIZE: usize = 640;
const ALIGN: [[f32; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];
fn unit(mut f: Vector) -> Result<Vector> {
    let n = f.iter().map(|x| x * x).sum::<f32>().sqrt();
    ensure!(n > 1e-6 && n.is_finite());
    f.iter_mut().for_each(|v| *v /= n);
    Ok(f)
}
fn sim(a: &Vector, b: &Vector) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x * y)
        .sum::<f32>()
        .clamp(-1., 1.)
}
fn protect(input: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
    let blob = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut result = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // Both DPAPI calls borrow the input and allocate the output with LocalAlloc.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &blob,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        } else {
            CryptUnprotectData(
                &blob,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        ensure!(!result.pbData.is_null());
        let bytes = std::slice::from_raw_parts_mut(result.pbData, result.cbData as usize);
        let copy = bytes.to_vec();
        bytes.fill(0);
        LocalFree(result.pbData.cast());
        Ok(copy)
    }
}
fn detect_face(net: &mut Session, crop: &RgbImage) -> Result<Option<[[f32; 2]; 5]>> {
    let scale = (SIZE as f32 / crop.width().max(crop.height()) as f32).min(4.);
    let small = imageops::resize(
        crop,
        (crop.width() as f32 * scale) as u32,
        (crop.height() as f32 * scale) as u32,
        imageops::FilterType::Triangle,
    );
    let mut data = vec![0.; SIZE * SIZE * 3];
    for (x, y, p) in small.enumerate_pixels() {
        for c in 0..3 {
            data[(c * SIZE + y as usize) * SIZE + x as usize] = p[2 - c] as f32;
        }
    }
    let out = net.run(ort::inputs![Tensor::from_array((
        [1, 3, SIZE, SIZE],
        data
    ))?])?;
    let mut candidates = vec![];
    for stride in [8, 16, 32] {
        let side = SIZE / stride;
        let get = |name: &str| -> Result<&[f32]> {
            Ok(out
                .get(format!("{name}_{stride}"))
                .context("YuNet output")?
                .try_extract_tensor::<f32>()?
                .1)
        };
        let (cls, obj, kps) = (get("cls")?, get("obj")?, get("kps")?);
        ensure!(cls.len() == side * side && obj.len() == cls.len() && kps.len() == 10 * cls.len());
        for i in 0..cls.len() {
            let score = (cls[i].clamp(0., 1.) * obj[i].clamp(0., 1.)).sqrt();
            if score < 0.82 || !score.is_finite() {
                continue;
            }
            let pts: [[f32; 2]; 5] = std::array::from_fn(|j| {
                [
                    (kps[i * 10 + j * 2] + (i % side) as f32) * stride as f32 / scale,
                    (kps[i * 10 + j * 2 + 1] + (i / side) as f32) * stride as f32 / scale,
                ]
            });
            if pts.iter().any(|[x, y]| {
                !x.is_finite()
                    || !y.is_finite()
                    || *x < 0.
                    || *y < 0.
                    || *x >= crop.width() as f32
                    || *y >= crop.height() as f32
            }) {
                continue;
            }
            let eyes = pts[1][0] - pts[0][0];
            if eyes < 15.
                || (pts[1][1] - pts[0][1]).abs() > eyes * 0.55
                || pts[2][0] < pts[0][0] - eyes * 0.1
                || pts[2][0] > pts[1][0] + eyes * 0.1
            {
                continue;
            }
            candidates.push((score, pts));
        }
    }
    candidates.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let Some((_, pts)) = candidates.first() else {
        return Ok(None);
    };
    let eyes = pts[1][0] - pts[0][0];
    if candidates
        .iter()
        .any(|(_, q)| (q[2][0] - pts[2][0]).hypot(q[2][1] - pts[2][1]) > eyes * 0.85)
    {
        return Ok(None);
    }
    Ok(Some(*pts))
}
// Fit the inverse similarity transform directly, from SFace coordinates to the source crop.
fn aligned(img: &RgbImage, pts: [[f32; 2]; 5]) -> Result<Vec<f32>> {
    let center = |p: [[f32; 2]; 5]| {
        [
            p.iter().map(|q| q[0]).sum::<f32>() / 5.,
            p.iter().map(|q| q[1]).sum::<f32>() / 5.,
        ]
    };
    let [x, y] = center(ALIGN);
    let [u, v] = center(pts);
    let (mut a, mut b, mut den) = (0., 0., 0.);
    for ([i, j], [s, t]) in ALIGN.into_iter().zip(pts) {
        let (dx, dy) = (i - x, j - y);
        a += dx * (s - u) + dy * (t - v);
        b += dx * (t - v) - dy * (s - u);
        den += dx * dx + dy * dy;
    }
    a /= den;
    b /= den;
    ensure!(a.is_finite() && b.is_finite() && a > 0.);
    let mut pixels = vec![0f32; 3 * 112 * 112];
    for j in 0..112 {
        for i in 0..112 {
            let (dx, dy) = (i as f32 - x, j as f32 - y);
            let (s, t) = (u + a * dx - b * dy, v + b * dx + a * dy);
            if s < 0. || t < 0. || s >= (img.width() - 1) as f32 || t >= (img.height() - 1) as f32 {
                continue;
            }
            let (px, py) = (s as u32, t as u32);
            let (f, g) = (s.fract(), t.fract());
            for c in 0..3 {
                let val = |x, y| img.get_pixel(x, y)[c] as f32;
                pixels[c * 112 * 112 + j * 112 + i] = (1. - g)
                    * ((1. - f) * val(px, py) + f * val(px + 1, py))
                    + g * ((1. - f) * val(px, py + 1) + f * val(px + 1, py + 1));
            }
        }
    }
    Ok(pixels)
}
fn descriptor(net: &mut Session, img: &RgbImage, pts: [[f32; 2]; 5]) -> Result<Vector> {
    let pixels = aligned(img, pts)?;
    let out = net.run(ort::inputs![Tensor::from_array((
        [1, 3, 112, 112],
        pixels
    ))?])?;
    unit(out[0].try_extract_tensor::<f32>()?.1.try_into()?)
}
fn associate(
    db: &Connection,
    person: Person,
    now: i64,
    feature: &Vector,
    taken: &HashSet<i64>,
) -> Result<i64> {
    let encrypted = protect(
        &feature
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect::<Vec<_>>(),
        true,
    )?;
    let tx = db.unchecked_transaction()?;
    let Some(start) = tx
        .query_row("SELECT start FROM events WHERE id=?", [person.id], |r| {
            r.get::<_, i64>(0)
        })
        .optional()?
    else {
        return Ok(0);
    };
    let mut scores = HashMap::<i64, f32>::new();
    let mut blocked = taken.clone();
    let mut known = HashSet::new();
    {
        let mut q=tx.prepare("SELECT r.profile,e.last,f.vector FROM events e JOIN reid_v1 r ON r.event=e.id LEFT JOIN face_v1 f ON f.event=e.id WHERE e.id<>? AND e.last>=? ORDER BY e.id DESC")?;
        let mut rows = q.query(params![person.id, now - 7 * 86400000])?;
        let mut counts = HashMap::<i64, u8>::new();
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            if row.get::<_, i64>(1)? >= start {
                blocked.insert(id);
            }
            let Ok(bytes) = row.get_ref(2)?.as_blob() else {
                continue;
            };
            known.insert(id);
            let n = counts.entry(id).or_default();
            if *n >= 4 {
                continue;
            }
            *n += 1;
            let Ok(raw) = protect(bytes, false) else {
                continue;
            };
            if raw.len() != 512 {
                continue;
            }
            let v: Vector = std::array::from_fn(|i| {
                f32::from_le_bytes([raw[4 * i], raw[4 * i + 1], raw[4 * i + 2], raw[4 * i + 3]])
            });
            let similarity = sim(&v, feature);
            if similarity.is_finite() {
                scores
                    .entry(id)
                    .and_modify(|s| *s = s.max(similarity))
                    .or_insert(similarity);
            }
        }
    }
    let mut ranked: Vec<_> = scores.into_iter().collect();
    ranked.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
    let pinned: Option<i64> = tx
        .query_row(
            "SELECT r.profile FROM reid_v1 r JOIN curated c ON c.event=r.event WHERE r.event=?",
            [person.id],
            |r| r.get(0),
        )
        .optional()?;
    let (id, score) = match ranked.first().copied() {
        _ if pinned.is_some() => (pinned.unwrap_or(person.id), 0.),
        Some((id, s))
            if s >= 0.50
                && !blocked.contains(&id)
                && ranked.get(1).is_none_or(|v| s - v.1 >= 0.08) =>
        {
            (id, s)
        }
        _ if person.profile > 0
            && !known.contains(&person.profile)
            && !blocked.contains(&person.profile) =>
        {
            (person.profile, 0.)
        }
        _ => (person.id, 0.),
    };
    tx.execute("INSERT INTO reid_v1(event,profile,similarity,feature) VALUES(?1,?2,0,X'') ON CONFLICT(event) DO UPDATE SET profile=?2,similarity=CASE WHEN profile<>?2 THEN 0 ELSE similarity END",params![person.id,id])?;
    tx.execute(
        "INSERT INTO face_v1(event,vector,score) VALUES(?,?,?)",
        params![person.id, encrypted, score],
    )?;
    tx.commit()?;
    Ok(id)
}
#[derive(Default)]
struct Pending {
    next: i64,
    last: i64,
    tries: u32,
    first: Option<Vector>,
    done: bool,
}
pub struct Faces {
    detector: Session,
    recognizer: Session,
    pub engine: &'static str,
    pending: HashMap<i64, Pending>,
}
impl Faces {
    // A seated person can have no visible hips. Require one face in the upper
    // part of the same detector box. No template is stored during this check.
    pub fn head_visible(&mut self, img: &RgbImage, [x, y, r, b]: [f32; 4]) -> Result<bool> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        let (left, top) = ((x * w) as u32, (y * h) as u32);
        let width = (r * w) as u32 - left;
        let height = ((b * h) as u32 - top).min((width as f32 * 1.5) as u32);
        if width < 45 || height < 45 {
            return Ok(false);
        }
        let crop = imageops::crop_imm(img, left, top, width, height).to_image();
        Ok(detect_face(&mut self.detector, &crop)?.is_some_and(|pts| {
            let [nx, ny] = pts[2];
            nx > width as f32 * 0.12 && nx < width as f32 * 0.88 && ny < height as f32 * 0.70
        }))
    }
    pub fn new(detector: Session, recognizer: Session, engine: &'static str) -> Self {
        Self {
            detector,
            recognizer,
            engine,
            pending: HashMap::new(),
        }
    }
    pub fn update(
        &mut self,
        db: &Connection,
        now: i64,
        jpeg: &[u8],
        people: &mut [Person],
        matcher: &mut reid::Matcher,
    ) -> Result<()> {
        self.pending.retain(|_, p| now - p.last < 2500);
        for p in people.iter() {
            self.pending.entry(p.id).or_default().last = now;
        }
        let Some(i) = people
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                p.observed
                    && p.score >= 0.52
                    && p.profile > 0
                    && self
                        .pending
                        .get(&p.id)
                        .is_some_and(|s| !s.done && s.next <= now)
                    && !people
                        .iter()
                        .any(|q| p.id != q.id && tracker::iou(p.rect, q.rect) > 0.25)
            })
            .min_by_key(|(_, p)| self.pending[&p.id].next)
            .map(|(i, _)| i)
        else {
            return Ok(());
        };
        let p = people[i];
        let s = self.pending.get_mut(&p.id).context("event")?;
        if s.tries == 0
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM face_v1 WHERE event=?)",
                [p.id],
                |r| r.get::<_, bool>(0),
            )?
        {
            s.done = true;
            return Ok(());
        }
        s.tries += 1;
        s.next = now + if s.tries <= 4 { 350 } else { 3000 };
        let img = decode_scaled(jpeg, 1500)?;
        let [x, y, r, b] = p.rect;
        let w = img.width() as f32;
        let h = img.height() as f32;
        let left = (w * x) as u32;
        let top = (h * (y - 0.03).max(0.)) as u32;
        let width = (w * r) as u32 - left;
        let height = ((h * b) as u32 - top).min((width as f32 * 1.5) as u32);
        if width < 45 || height < 45 {
            return Ok(());
        }
        let crop = imageops::crop_imm(&img, left, top, width, height).to_image();
        let Some(pts) = detect_face(&mut self.detector, &crop)? else {
            return Ok(());
        };
        if pts[2][1] > height as f32 * 0.75 {
            return Ok(());
        }
        let v = descriptor(&mut self.recognizer, &crop, pts)?;
        if let Some(prev) = s.first.take()
            && sim(&prev, &v) >= 0.58
        {
            let combined = unit(std::array::from_fn(|k| prev[k] + v[k]))?;
            let occupied = people
                .iter()
                .filter(|q| q.id != p.id)
                .map(|q| q.profile)
                .collect();
            let profile = associate(db, p, now, &combined, &occupied)?;
            s.done = true;
            matcher.set_profile(p.id, profile);
            people[i].profile = profile;
        } else {
            s.first = Some(v);
            s.next = now + 350;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn event(db: &Connection, t: i64, profile: i64) -> Result<Person> {
        db.execute(
            "INSERT INTO events(start,last,score,clip,offset,photo) VALUES(?,?,0.9,'a',1,X'0102')",
            [t, t + 100],
        )?;
        let id = db.last_insert_rowid();
        db.execute("INSERT INTO reid_v1 VALUES(?,?,0.9,X'')", [id, profile])?;
        Ok(Person {
            id,
            profile,
            ..Default::default()
        })
    }
    #[test]
    fn change_outfit_conflict_deletion_and_reopen() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("test.db");
        let video = tmp.path().join("a");
        std::fs::write(&video, b"untouched")?;
        let db = database(&path)?;
        let mut a = [0.; 128];
        a[0] = 1.;
        let mut b = [0.; 128];
        b[1] = 1.;
        let first = event(&db, 1000, 1)?;
        assert_eq!(associate(&db, first, 1000, &a, &HashSet::new())?, 1);
        let blob: Vec<u8> = db.query_row("SELECT vector FROM face_v1", [], |r| r.get(0))?;
        assert_ne!(blob.len(), 512);
        assert_eq!(protect(&blob, false)?.len(), 512);
        drop(db);
        let db = database(&path)?;
        let next = event(&db, 5000, 2)?;
        assert_eq!(associate(&db, next, 5000, &a, &HashSet::new())?, 1);
        let other = event(&db, 9000, 1)?;
        assert_eq!(associate(&db, other, 9000, &b, &HashSet::new())?, other.id);
        assert_eq!(browse(&path, &today(0), 0, Some(1))?.0, 2);
        delete_event(&path, first.id)?;
        for table in [
            "events WHERE id",
            "reid_v1 WHERE event",
            "face_v1 WHERE event",
        ] {
            assert_eq!(
                db.query_row(
                    &format!("SELECT COUNT(*) FROM {table}=?"),
                    [first.id],
                    |r| r.get::<_, usize>(0)
                )?,
                0
            );
        }
        assert_eq!(browse(&path, &today(0), 0, Some(1))?.0, 1);
        assert_eq!(std::fs::read(video)?, b"untouched");
        assert_eq!(associate(&db, first, 11000, &a, &HashSet::new())?, 0);
        let blocked = event(&db, 12000, 4)?;
        assert_eq!(associate(&db, blocked, 12000, &a, &HashSet::from([1]))?, 4);
        purge(&db, 10 * 86400000)?;
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM face_v1", [], |r| r.get::<_, usize>(0))?,
            0
        );
        Ok(())
    }
}
