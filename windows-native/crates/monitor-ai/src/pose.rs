use super::*;
struct Check {
    rect: [f32; 4],
    seen: i64,
    next: i64,
    passed: bool,
    misses: u8,
    hits: u8,
}
pub struct Gate {
    net: Session,
    pub engine: &'static str,
    cache: Vec<Check>,
}
impl Gate {
    pub fn new(net: Session, engine: &'static str) -> Self {
        Self {
            net,
            engine,
            cache: vec![],
        }
    }
    pub fn filter(
        &mut self,
        img: &RgbImage,
        dets: Vec<Person>,
        now: i64,
        mut faces: Option<&mut face::Faces>,
    ) -> Result<Vec<Person>> {
        self.cache.retain(|v| now >= v.seen && now - v.seen <= 650);
        let mut keep = Vec::new();
        let mut budget = 4;
        for p in dets {
            let closest = self
                .cache
                .iter()
                .enumerate()
                .filter(|(_, v)| v.seen != now)
                .map(|(i, v)| (i, tracker::iou(v.rect, p.rect)))
                .filter(|(_, o)| *o >= 0.55)
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let i = if let Some((i, _)) = closest {
                i
            } else {
                if p.score < 0.45 || budget == 0 {
                    continue;
                }
                self.cache.push(Check {
                    rect: p.rect,
                    seen: now,
                    next: 0,
                    passed: false,
                    misses: 0,
                    hits: 0,
                });
                self.cache.len() - 1
            };
            let c = &mut self.cache[i];
            c.seen = now;
            c.rect = p.rect;
            // A steep score drop can be a person moving out from in front of an object.
            // Never carry a previous successful pose over to this weak detection.
            if c.passed && p.score < 0.45 {
                c.passed = false;
                c.hits = 0;
                c.next = now;
            }
            if now >= c.next && budget > 0 {
                budget -= 1;
                let weak = p.score < 0.73;
                let valid = verify(&mut self.net, img, p.rect, weak)?
                    || (p.score >= 0.52
                        && faces
                            .as_deref_mut()
                            .is_some_and(|f| f.head_visible(img, p.rect).unwrap_or(false)));
                if valid {
                    c.hits = c.hits.saturating_add(1);
                    c.passed |= c.hits >= if weak { 3 } else { 2 };
                    c.misses = 0;
                    c.next = now
                        + if c.passed {
                            if weak { 800 } else { 1800 }
                        } else {
                            140
                        };
                } else {
                    c.hits = 0;
                    c.misses = c.misses.saturating_add(1);
                    if c.misses >= 2 {
                        c.passed = false;
                    }
                    c.next = now + if c.misses >= 4 { 1100 } else { 290 };
                }
            }
            if c.passed {
                keep.push(p);
            }
        }
        Ok(keep)
    }
}
fn verify(net: &mut Session, img: &RgbImage, [x, y, r, b]: [f32; 4], weak: bool) -> Result<bool> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let side = ((r - x) * w).max((b - y) * h) * 1.22;
    if side < 25. {
        return Ok(false);
    }
    let (left, top) = (((r + x) * w - side) * 0.5, ((b + y) * h - side) * 0.5);
    let mut rgb = vec![0f32; 256 * 256 * 3];
    for j in 0..256 {
        let v = top + j as f32 * side / 256.;
        if v < 0. || v >= h - 1. {
            continue;
        }
        for i in 0..256 {
            let u = left + i as f32 * side / 256.;
            if u < 0. || u >= w - 1. {
                continue;
            }
            let (a, d) = (u as u32, v as u32);
            let (f, g) = (u.fract(), v.fract());
            for c in 0..3 {
                let val = |x, y| img.get_pixel(x, y)[c] as f32;
                rgb[(j * 256 + i) * 3 + c] = ((1. - g)
                    * ((1. - f) * val(a, d) + f * val(a + 1, d))
                    + g * ((1. - f) * val(a, d + 1) + f * val(a + 1, d + 1)))
                    / 255.;
            }
        }
    }
    let out = net.run(ort::inputs![Tensor::from_array(([1, 256, 256, 3], rgb))?])?;
    let (_, conf) = out["Identity_1"].try_extract_tensor::<f32>()?;
    let (_, points) = out["Identity"].try_extract_tensor::<f32>()?;
    ensure!(
        conf.len() == 1 && points.len() == 195,
        "unexpected pose model"
    );
    // Reject keypoints on the edge of the padded crop (a neighbouring person).
    let nx = (left + points[0] * side / 256.) / w;
    let ny = (top + points[1] * side / 256.) / h;
    Ok(plausible(conf[0], points)
        && (!weak || conf[0] >= 0.88)
        && nx > x
        && nx < r
        && ny > y
        && ny < y + (b - y) * 0.7)
}
fn plausible(conf: f32, pts: &[f32]) -> bool {
    if !conf.is_finite() || conf < 0.55 {
        return false;
    }
    let visible = |i: usize| {
        let v = &pts[5 * i..5 * i + 5];
        v[3] > 0. && v[4] > 0. && (0.0..256.).contains(&v[0]) && (0.0..256.).contains(&v[1])
    };
    let arms = (11..17).filter(|i| visible(*i)).count();
    let legs = (23..29).filter(|i| visible(*i)).count();
    let head = (0..11).filter(|i| visible(*i)).count();
    (visible(11) || visible(12)) && arms >= 2 && (head >= 3 || legs >= 3)
}
#[cfg(test)]
mod tests {
    #[test]
    fn rejects_clothing_without_plausible_body() {
        let mut pts = [1.; 195];
        assert!(!super::plausible(0.002, &pts));
        assert!(super::plausible(0.95, &pts));
        pts[55..85].fill(0.);
        assert!(!super::plausible(0.99, &pts));
    }
}
