use super::super::{
    Api, Application, Arc, Cell, Duration, PANEL, PreviewHub, RuntimeStatus, RwLock, Timer,
    open_panel, player::Command, restore, tests::red_frame, visible,
};
use super::{Page, list};
use axum::{Json, Router, body::Body, routing::get};

use monitor_storage::Settings;
use serde_json::json;
use std::{convert::Infallible, rc::Rc};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

fn fixture(runtime: &tokio::runtime::Runtime, settings: Settings) -> Api {
    let routes=Router::new()
        .route("/api/cameras",get(||async{Json(json!({"selected_id":"local:1","cameras":[{"id":"local:1","name":"测试摄像头","online":true,"stream_url":"/stream","audio_url":"/api/audio/pcm"}]}))}))
        .route("/api/selected_capture_info",get(||async{Json(json!({"requested_width":1280,"requested_height":720,"actual_width":1280,"actual_height":720,"recording_mode":"off"}))}))
        .route("/api/selected_stats",get(||async{Json(json!({"fps":25.0}))}))
        .route("/api/visits",get(||async{Json(json!([{"id":10,"person_id":"测试访客","note":"备注","status":"在场","appeared_at":"2026-01-01 10:00"}]))}))
        .route("/api/recordings",get(||async{Json(json!([{"day":"2026-01-01","items":[{"filename":"demo.mp4","relative_path":"active:demo.mp4","device_id":"local","device_name":"本机"}]}]))}))
        .route("/stream",get(||async{
            Body::from_stream(futures_util::stream::unfold((),|()|async{
                tokio::time::sleep(Duration::from_millis(40)).await;
                let jpeg=red_frame();
                let mut packet=format!("--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",jpeg.len()).into_bytes();
                packet.extend(jpeg);
                Some((Ok::<_,Infallible>(packet),()))
            }))
        }));
    Api {
        local: None,
        handle: runtime.handle().clone(),
        routes,
        settings: Arc::new(RwLock::new(settings)),
    }
}

#[test]
fn in_process_routes() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let api = fixture(&rt, Settings::default());
    rt.block_on(async {
        assert_eq!(
            api.get("/api/cameras").await.unwrap()["selected_id"],
            "local:1"
        );
        assert!(api.get("/").await.is_err());
        let (tx, mut rx) = tokio::sync::watch::channel(None);
        let job = tokio::spawn(async move { api.video("/stream", tx).await });
        tokio::time::timeout(Duration::from_secs(5), rx.changed())
            .await
            .unwrap()
            .unwrap();
        assert!(rx.borrow().is_some());
        job.abort();
    });
}

#[test]
#[ignore = "requires an interactive Windows desktop"]
fn panel_smoke() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let clip = std::env::var_os("MONITOR_TEST_MP4");
    if let Some(path) = &clip {
        std::fs::copy(path, dir.path().join("demo.mp4")).unwrap();
    }
    use monitor_media::ai;
    ai::host::init(dir.path().to_owned()).unwrap();
    ai::host::configure(1).unwrap();
    let db = ai::database(&ai::host::path()).unwrap();
    db.execute("INSERT INTO events(start,last,score,clip,offset,photo) VALUES(unixepoch()*1000,unixepoch()*1000+500,0.89,'active:demo.mp4',5,?)", [red_frame()]).unwrap();
    drop(db);
    let settings = Settings {
        recording_root: dir.path().to_owned(),
        ..Settings::default()
    };
    let status = Arc::new(RwLock::new(RuntimeStatus::new(&settings)));
    {
        let mut state = status.write().unwrap();
        state.recording_active = true;
        state.recording_file = r"F:\monitor\2026-12-18\2026-12-18_18-00-00_01.partial.mp4".into();
    }
    let mut preview = Some(monitor_media::NativeFrame {
        width: 3840,
        height: 2160,
        pixels: [0, 0, 255, 255].repeat(3840 * 2160),
    });
    let api = fixture(&rt, settings);
    let passed = Rc::new(Cell::new(false));
    let result = passed.clone();
    Application::new()
        .with_assets(super::super::design::Assets)
        .run(move |cx| {
            let hub = PreviewHub::new();
            let panel = open_panel(
                cx,
                hub.clone(),
                status.clone(),
                "https://127.0.0.1:8000".into(),
                api,
            )
            .unwrap();
            cx.spawn(async move |cx| {
                let mut step = 0;
                let interval = std::env::var("MONITOR_TEST_STEP_MS")
                    .ok()
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(100);
                for _ in 0..250 {
                    Timer::after(Duration::from_millis(interval)).await;
                    let count = status.read().unwrap().preview_clients;
                    let ok = panel
                        .update(cx, |p, cx| {
                            let d = &p.workspace.data;
                            if !d.error.is_empty() {
                                eprintln!("error: {}", d.error);
                                return false;
                            }
                            if d.busy {
                                return true;
                            }
                            match step {
                                0 if count == 1 => hub.publish_native(preview.take().unwrap()),
                                1 if p.frame.is_some() => unsafe {
                                    PostMessageW(
                                        Some(PANEL.get().unwrap()),
                                        WM_CLOSE,
                                        Default::default(),
                                        Default::default(),
                                    )
                                    .unwrap()
                                },
                                2 if !visible() && count == 0 => {
                                    restore();
                                }
                                3 if visible() && count == 1 => p.select(Page::Monitor, cx),
                                4 if d.image.is_some() && count == 0 => {
                                    assert!(list(&d.visits).is_empty());
                                    p.select(Page::History, cx);
                                }
                                5 if list(&d.visits).len() == 1 && d.timeline.fixture_timeline() => p.select(Page::Devices, cx),
                                6 if d.quality[0] == 1280 => {
                                    use super::devices::DevicePage;
                                    let next = match d.device_page {
                                        DevicePage::Capture => Some((DevicePage::Schedule, 60)),
                                        DevicePage::Schedule => Some((DevicePage::Remote, 61)),
                                        DevicePage::Remote => None,
                                    };
                                    if let Some((page, marker)) = next {
                                        p.workspace.data.device_page = page;
                                        cx.notify();
                                        eprintln!("native step {marker} passed");
                                        return true;
                                    }
                                    p.select(Page::Recordings, cx);
                                }
                                7 if list(&d.clips).len() == 1 => {
                                    if clip.is_some() {
                                        p.play_clip(d.clips[0]["items"][0].clone(), cx);
                                    } else {
                                        step = 11;
                                    }
                                }
                                8 if d.image.is_some()
                                    && d.player
                                        .as_ref()
                                        .is_some_and(|player| player.progress.borrow().playing) =>
                                {
                                    let frame = d.image.as_ref().unwrap().as_bytes(0).unwrap();
                                    if !frame.chunks_exact(4).any(|p| p[1] > 80 && p[3] > 0) {
                                        return false;
                                    }
                                    d.player
                                        .as_ref()
                                        .unwrap()
                                        .commands
                                        .send(Command::Toggle)
                                        .unwrap();
                                }
                                9 if d
                                    .player
                                    .as_ref()
                                    .is_some_and(|player| !player.progress.borrow().playing) =>
                                {
                                    d.player
                                        .as_ref()
                                        .unwrap()
                                        .commands
                                        .send(Command::Seek(3.))
                                        .unwrap();
                                }
                                10 if d.player.as_ref().is_some_and(|player| {
                                    player.progress.borrow().seconds >= 2.8
                                }) =>
                                {
                                    d.player
                                        .as_ref()
                                        .unwrap()
                                        .commands
                                        .send(Command::Toggle)
                                        .unwrap();
                                }
                                11 if d
                                    .player
                                    .as_ref()
                                    .is_some_and(|player| player.progress.borrow().playing) => {}
                                12 => p.select(Page::People, cx),
                                13 if d.people.fixture_ready() => {
                                    if clip.is_some() {
                                        let mut event=d.clips[0]["items"][0].clone();
                                        event["start_seconds"]=json!(3.0);
                                        p.select(Page::Recordings,cx);
                                        p.play_clip(event,cx);
                                    } else { step=14; }
                                }
                                14 if d.marks == [(5.,5.5)] && d.image.is_some()
                                    && d.player.as_ref().is_some_and(|v|v.progress.borrow().seconds>=2.8) => {}
                                15 => p.select(Page::People,cx),
                                16 if d.people.fixture_ready() => p.remove_person_event(1,cx),
                                17 if d.people.fixture_ready() => {
                                    assert_eq!(ai::history(&ai::host::path(),&ai::today(0),0).unwrap().0,1);
                                    p.remove_person_event(1,cx);
                                }
                                18 if !d.people.fixture_ready() => {
                                    assert_eq!(ai::history(&ai::host::path(),&ai::today(0),0).unwrap().0,0);
                                    let db=ai::database(&ai::host::path()).unwrap();
                                    for _ in 0..2{
                                        db.execute("INSERT INTO events(start,last,score,clip,offset,photo) VALUES(unixepoch()*1000,unixepoch()*1000+1000,0.8,'test',5,?)",[red_frame()]).unwrap();
                                        let id=db.last_insert_rowid();
                                        db.execute("INSERT INTO reid_v1 VALUES(?1,?1,0,X'')",[id]).unwrap();
                                    }
                                    p.open_directory(true,cx);
                                }
                                19 if d.people.fixture_profiles().len()==2=>{
                                    p.edit_profile(ai::profiles::Change::Name(2,"小明".into()),cx);
                                }
                                20 if d.people.fixture_profiles().contains(&(2,"小明".into(),1))=>{
                                    p.edit_profile(ai::profiles::Change::Merge{source:3,target:2},cx);
                                }
                                21 if d.people.fixture_profiles()==[(2,"小明".into(),2)]=>{
                                    p.edit_profile(ai::profiles::Change::Split{event:3,source:2},cx);
                                }
                                22 if d.people.fixture_profiles()==[(4,String::new(),1),(2,"小明".into(),1)]=>{
                                    let db=ai::database(&ai::host::path()).unwrap();
                                    let base:i64=db.query_row("SELECT unixepoch('now','localtime','start of day','+12 hours','utc')*1000",[],|r|r.get(0)).unwrap();
                                    for i in 0..15 {
                                        let t=base+i.min(12)*2000;
                                        db.execute("INSERT INTO events(start,last,score,clip,offset,photo) VALUES(?1,?1+1000,0.9,'',0,?2)",(t,red_frame())).unwrap();
                                        if i<14 { db.execute("INSERT INTO reid_v1 VALUES(?1,36,0,X'')",[db.last_insert_rowid()]).unwrap(); }
                                    }
                                    p.select(Page::History,cx);
                                }
                                23 if d.timeline.fixture_group(None)=>p.log_detail(Some(36),0,cx),
                                24 if d.timeline.fixture_group(Some(0))=>p.log_detail(Some(36),1,cx),
                                25 if d.timeline.fixture_group(Some(1))=>p.log_detail(None,0,cx),
                                26 if d.timeline.fixture_group(None)=>{p.select(Page::People,cx);p.open_directory(false,cx);}
                                27 if d.people.fixture_expanded(None,1)=>p.expand_events(Some((36,0)),cx),
                                28 if d.people.fixture_expanded(Some(0),12)=>p.expand_events(Some((36,1)),cx),
                                29 if d.people.fixture_expanded(Some(1),2)=>p.expand_events(None,cx),
                                30 if d.people.fixture_expanded(None,1)=>p.select(Page::System,cx),
                                31 => p.select(Page::Local, cx),
                                32 if count == 1 => {
                                    result.set(true);
                                    return false;
                                }
                                _ => return true,
                            }
                            eprintln!("native step {step} passed");
                            step += 1;
                            true
                        })
                        .unwrap();
                    if !ok {
                        break;
                    }
                }
                eprintln!("stopped at {step}");
                cx.update(|cx| cx.quit()).unwrap();
            })
            .detach();
        });
    assert!(passed.get());
}

#[test]
#[ignore = "Requires an existing local AI database via MONITOR_TEST_PEOPLE_DB"]
fn local_grouped_snapshots() -> anyhow::Result<()> {
    use monitor_media::ai;
    let path = std::path::PathBuf::from(std::env::var_os("MONITOR_TEST_PEOPLE_DB").unwrap());
    assert!(path.is_file());
    let day = ai::today(0);
    let groups = ai::daily_people(&path, &day)?;
    let mut total = 0;
    let mut decoded = 0;
    for (index, group) in groups.iter().enumerate() {
        let page = index / 12;
        let cover = ai::grouped_events(&path, &day, page, None)?;
        assert_eq!(cover.count, groups.len());
        assert_eq!(cover.events.iter().filter(|e| e.id == group.visits[0].id).count(), 1);
        let mut ids = Vec::new();
        for n in 0..group.visits.len().div_ceil(12) {
            let view = ai::grouped_events(&path, &day, page, Some((group.profile, n)))?;
            for event in view.events.iter().filter(|e| e.profile == group.profile &&
                (e.profile > 0 || e.id == group.visits[0].id)) {
                if !event.photo.is_empty() {
                    super::super::decode(&event.photo)?;
                    decoded += 1;
                }
                ids.push((event.id, event.start, event.end));
            }
        }
        assert_eq!(ids, group.visits.iter().map(|v| (v.id, v.start, v.end)).collect::<Vec<_>>());
        total += ids.len();
        eprintln!("verified {} visits on {} pages", ids.len(), ids.len().div_ceil(12));
    }
    eprintln!("groups={} visits={total} decoded={decoded}", groups.len());
    assert!(decoded > 0);
    Ok(())
}
