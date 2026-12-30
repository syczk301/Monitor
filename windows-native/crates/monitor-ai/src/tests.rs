use super::*;
fn header(t: i64) -> Header {
    Header {
        time: t,
        clip: "2026-12-18/test.partial.mp4".into(),
        len: 0,
        snapshots: true,
        reid: false,
        face: false,
    }
}
fn person(x: f32, score: f32) -> Person {
    Person {
        rect: [x, 0.1, x + 0.2, 0.9],
        score,
        id: 0,
        profile: 0,
        observed: false,
    }
}
#[test]
fn confirmed_tracks_and_no_duplicate_ids() -> Result<()> {
    let db = database(Path::new(":memory:"))?;
    let mut tracks = tracker::Tracks::default();
    let img = RgbImage::new(48, 36);
    let run = |tr: &mut tracker::Tracks, t: i64, dets| tr.step(&db, &header(t), dets, &img);
    assert!(run(&mut tracks, 100, vec![person(0., 0.3)])?.is_empty());
    assert!(run(&mut tracks, 400, vec![person(0., 0.8), person(0.7, 0.9)])?.is_empty());
    for t in [700, 1000, 1300] {
        assert!(run(&mut tracks, t, vec![person(0., 0.8), person(0.7, 0.9)])?.is_empty());
    }
    let first = run(
        &mut tracks,
        1500,
        vec![person(0.68, 0.9), person(0.02, 0.8)],
    )?;
    assert_eq!(first.len(), 2);
    assert_ne!(first[0].id, first[1].id);
    let weak = run(&mut tracks, 1700, vec![person(0.04, 0.25)])?;
    assert_eq!(weak[0].id, first[0].id);
    assert!(run(&mut tracks, 2200, vec![])?.is_empty());
    for t in [6000, 6300, 6600, 6900] {
        assert!(run(&mut tracks, t, vec![person(0., 0.8)])?.is_empty());
    }
    let new = run(&mut tracks, 7200, vec![person(0., 0.8)])?;
    assert!(new[0].id > first[1].id);
    let bytes: Vec<u8> = db.query_row("SELECT photo FROM events LIMIT 1", [], |r| r.get(0))?;
    assert!(image::load_from_memory(&bytes).is_ok());
    Ok(())
}
#[test]
fn segmented_recording_and_retention() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("ai.db");
    let db = database(&path)?;
    let now = chrono::Utc::now().timestamp_millis();
    let mut tr = tracker::Tracks::default();
    for i in 0..10 {
        let mut h = header(now + i * 300);
        if i >= 5 {
            h.clip = "2026-12-18/next.partial.mp4".into();
        }
        h.snapshots = false;
        tr.step(&db, &h, vec![person(0., 0.8)], &RgbImage::new(48, 36))?;
    }
    let (n, events) = history(&path, &date(now, "%Y-%m-%d"), 0)?;
    assert_eq!(n, 1);
    assert!(events.iter().all(|e| e.photo.is_empty()));
    assert_eq!(events[0].clip, "active:2026-12-18/test.mp4");
    assert_eq!(marks(&path, &events[0].clip)?, vec![(0., 1.2)]);
    assert_eq!(marks(&path, "active:2026-12-18/next.mp4")?, vec![(0., 1.2)]);
    purge(&db, now + 8 * 86400000)?;
    assert!(marks(&path, &events[0].clip)?.is_empty());
    Ok(())
}
#[test]
fn invalid_input_is_rejected() {
    assert!(decode(&[1, 2, 3]).is_err());
    assert_eq!(tracker::iou([0., 0., 0.5, 0.5], [0.5, 0.5, 1., 1.]), 0.);
}

#[test]
fn wide_crop_keeps_its_shape() -> Result<()> {
    let db = database(Path::new(":memory:"))?;
    let mut tracks = tracker::Tracks::default();
    let image = RgbImage::new(500, 100);
    for t in [100, 400, 700, 1000, 1300] {
        tracks.step(
            &db,
            &header(t),
            vec![Person {
                id: 0,
                profile: 0,
                observed: false,
                rect: [0., 0., 1., 1.],
                score: 0.9,
            }],
            &image,
        )?;
    }
    let bytes: Vec<u8> = db.query_row("SELECT photo FROM events LIMIT 1", [], |r| r.get(0))?;
    let photo = image::load_from_memory(&bytes)?;
    assert_eq!((photo.width(), photo.height()), (120, 24));
    Ok(())
}
#[test]
fn delete_during_active_visit_does_not_recreate_event() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("ai.db");
    let db = database(&path)?;
    let mut tracks = tracker::Tracks::default();
    let image = RgbImage::new(100, 100);
    for t in [100, 400, 700, 1000, 1300, 1900, 2100, 2400] {
        let v = tracks.step(&db, &header(t), vec![person(0., 0.8)], &image)?;
        if t == 1300 {
            delete_event(&path, v[0].id)?;
        }
        if t >= 1900 {
            assert!(v.is_empty());
        }
    }
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM events", [], |r| r.get::<_, usize>(0))?,
        0
    );
    Ok(())
}

#[test]
fn weak_transient_and_intermittent_detections_leave_no_data() -> Result<()> {
    for pattern in [
        vec![0.69; 35],
        vec![0.99; 9],
        vec![0.5, 0.99].repeat(20),
        vec![0.55; 20].into_iter().chain([0.99, 0.95]).collect(),
    ] {
        let db = database(Path::new(":memory:"))?;
        let mut tracks = tracker::Tracks::default();
        let img = RgbImage::new(100, 100);
        for (i, score) in pattern.into_iter().enumerate() {
            assert!(
                tracks
                    .step(&db, &header(i as i64 * 100), vec![person(0., score)], &img)?
                    .is_empty()
            );
        }
        for table in ["events", "face_v1", "reid_v1"] {
            assert_eq!(
                db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
        }
    }
    Ok(())
}
#[test]
fn sustained_threshold_saves_once_with_correct_start() -> Result<()> {
    let db = database(Path::new(":memory:"))?;
    let mut tracks = tracker::Tracks::default();
    let img = RgbImage::new(100, 100);
    for t in [0, 350, 700, 1050, 1400, 1750, 2100] {
        let v = tracks.step(
            &db,
            &header(t),
            vec![person(0., if t == 0 { 0.50 } else { 0.70 })],
            &img,
        )?;
        assert_eq!(v.len(), usize::from(t >= 1400));
    }
    let row = db.query_row(
        "SELECT count(*),start,offset,length(photo) FROM events",
        [],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        },
    )?;
    assert_eq!((row.0, row.1), (1, 350));
    assert!((row.2 - 0.35).abs() < 0.00001 && row.3 > 0);
    Ok(())
}

#[test]
fn pose_gap_preserves_only_confirmed_visits() -> Result<()> {
    let db = database(Path::new(":memory:"))?;
    let mut tracks = tracker::Tracks::default();
    let img = RgbImage::new(48, 36);
    let raw = [person(0., 0.9), person(0.7, 0.9)];
    let mut id = 0;
    for t in (0..=1200).step_by(300) {
        let v = tracks.observe(&db, &header(t), vec![raw[0]], &raw, &img)?;
        if t == 1200 {
            id = v[0].id;
        }
    }
    for t in (1800..=18000).step_by(300) {
        assert!(
            tracks
                .observe(&db, &header(t), vec![], &raw, &img)?
                .is_empty()
        );
    }
    assert_eq!(
        tracks.step(&db, &header(18300), vec![raw[0]], &img)?[0].id,
        id
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))?,
        1
    );
    for t in (18600..=22500).step_by(300) {
        tracks.step(&db, &header(t), vec![], &img)?;
    }
    for t in (22800..=24000).step_by(300) {
        let v = tracks.step(&db, &header(t), vec![raw[0]], &img)?;
        if t == 24000 {
            assert_ne!(v[0].id, id);
        }
    }
    Ok(())
}
