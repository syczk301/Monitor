use super::*;
use axum::extract::ConnectInfo;
use base64::{Engine, engine::general_purpose::STANDARD};
use monitor_media::ai::{
    self, host,
    profiles::{self, Change},
};

#[derive(Clone)]
struct Analysis {
    settings: Arc<RwLock<Settings>>,
    db: PathBuf,
    code: Arc<str>,
}

pub(super) fn routes<S: Clone + Send + Sync + 'static>(
    settings: Arc<RwLock<Settings>>,
    data: PathBuf,
) -> Router<S> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS random source");
    let code = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    Router::new()
        .route("/analysis",get(||async{(
            [(header::CONTENT_SECURITY_POLICY,"default-src 'self'; img-src 'self' data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"),
             (header::CACHE_CONTROL,"no-store"),(header::REFERRER_POLICY,"no-referrer")],
            Html(include_str!("../../../assets/web/analysis.html"))
        )}))
        .route("/api/analysis",post(request))
        .layer(axum::extract::DefaultBodyLimit::max(4096))
        .with_state(Analysis{settings,db:data.join("people.db"),code:code.into()})
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    List {
        day: u8,
        page: usize,
        profile: Option<i64>,
        expanded: Option<i64>,
        detail: usize,
        directory: bool,
        #[serde(default)]
        known: Vec<i64>,
    },
    Mode {
        value: u8,
    },
    Name {
        id: i64,
        name: String,
    },
    Merge {
        source: i64,
        target: i64,
    },
    Split {
        event: i64,
        source: i64,
    },
    Delete {
        event: i64,
    },
    Access,
}
fn local(peer: SocketAddr, h: &HeaderMap, uri: &axum::http::Uri) -> bool {
    // HTTP/2 carries :authority in the URI, HTTP/1.1 uses Host.
    let authority = match (uri.authority(), h.get(header::HOST)) {
        (Some(a), Some(host)) if a.as_str().as_bytes() != host.as_bytes() => return false,
        (Some(a), _) => Some(a.clone()),
        (None, host) => host
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse().ok()),
    };
    peer.ip().is_loopback()
        && ![
            "forwarded",
            "x-forwarded-for",
            "x-forwarded-host",
            "x-real-ip",
        ]
        .iter()
        .any(|k| h.contains_key(*k))
        && authority.is_some_and(|a| matches!(a.host(), "127.0.0.1" | "localhost" | "[::1]"))
}
async fn request(
    State(state): State<Analysis>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    uri: axum::http::Uri,
    h: HeaderMap,
    Json(action): Json<Action>,
) -> Response {
    let local = local(peer, &h, &uri);
    let deny = || {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error":"请提供采集电脑的访问码"})),
        )
            .into_response()
    };
    if h.get("x-monitor-ui").and_then(|x| x.to_str().ok()) != Some("analysis")
        || h.get("sec-fetch-site").is_some_and(|v| v != "same-origin")
        || (!local
            && (matches!(action, Action::Access)
                || h.get("x-monitor-code").and_then(|v| v.to_str().ok()) != Some(&state.code)))
    {
        return deny();
    }
    let (status, payload) =
        match tokio::task::spawn_blocking(move || state.run(action, local)).await {
            Ok(Ok(v)) => (StatusCode::OK, v),
            Ok(Err(e)) => {
                let msg = e.to_string();
                (StatusCode::BAD_REQUEST, json!({"error":msg}))
            }
            Err(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"error":"读取分析记录失败"}),
            ),
        };
    (
        status,
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(payload),
    )
        .into_response()
}

fn photo(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        String::new()
    } else {
        format!("data:image/jpeg;base64,{}", STANDARD.encode(bytes))
    }
}

impl Analysis {
    fn run(&self, op: Action, local: bool) -> Result<Value> {
        let db = &self.db;
        let id = match op {
            Action::Access => return Ok(json!({"code":self.code.as_ref()})),
            Action::Mode { value } => {
                anyhow::ensure!(value <= 4 && host::path() == *db, "模式不可用");
                host::configure(value)?;
                return Ok(json!({"mode":host::mode()}));
            }
            Action::Delete { event } => {
                ai::delete_event(db, event)?;
                return Ok(json!({"deleted":event}));
            }
            Action::Name { id, name } => profiles::change(db, Change::Name(id, name))?,
            Action::Merge { source, target } => {
                profiles::change(db, Change::Merge { source, target })?
            }
            Action::Split { event, source } => {
                profiles::change(db, Change::Split { event, source })?
            }
            Action::List {
                day,
                page,
                profile,
                expanded,
                detail,
                directory,
                known,
            } => {
                anyhow::ensure!(
                    day <= 7 && page < 1000 && detail < 1000 && profile.is_none_or(|id| id > 0),
                    "无效的日期或页码"
                );
                let date = ai::today(day.into());
                let live = host::state();
                let mut data = json!({"date":date,"local":local,"mode":host::mode(),"status":{
                "engine":live.engine,"pose":live.pose,"reid":live.reid,"face":live.face,"failed":!live.error.is_empty(),
                "fps":live.fps,"ms":live.ms,"people":live.people.len()}});
                if directory {
                    let (count, entries) = profiles::directory(db, page)?;
                    data["count"] = json!(count);
                    data["page"] = json!(page);
                    data["rows"] = Value::Array(
                        entries
                            .into_iter()
                            .map(|p| {
                                json!({"id":p.id,"name":p.name,"visits":p.events,
                    "last":ai::date(p.last,"%m-%d %H:%M:%S"),"photo":photo(&p.photo)})
                            })
                            .collect(),
                    );
                    return Ok(data);
                }
                let view = if let Some(id) = profile {
                    let (count, events) = ai::browse(db, &date, page, Some(id))?;
                    ai::EventPage {
                        count,
                        page,
                        events,
                        ..Default::default()
                    }
                } else {
                    ai::grouped_events(db, &date, page, expanded.map(|id| (id, detail)))?
                };
                let settings = self.settings.read().expect("settings").clone();
                data["count"] = json!(view.count);
                data["page"] = json!(view.page);
                data["rows"]=Value::Array(view.events.iter().map(|e|{
                let ready=!e.clip.is_empty() && resolve_recording(&settings,&e.clip).is_ok();
                let group=view.headers.get(&e.id).map(|g|json!({"first":ai::date(g.first,"%H:%M:%S"),"last":ai::date(g.last,"%H:%M:%S"),
                    "duration":g.duration,"count":g.count,"detail":g.detail}));
                json!({"id":e.id,"profile":e.profile,"name":e.name,"photo":if known.contains(&e.id){None}else{Some(photo(&e.photo))},"score":e.score,
                    "start":ai::date(e.start,"%m-%d %H:%M:%S"),"end":ai::date(e.end,"%H:%M:%S"),"duration":e.end-e.start,
                    "visits":e.visits,"face":e.face,"similarity":e.similarity,"manual":e.manual,"group":group,
                    "active":live.people.iter().any(|p|p.id==e.id),"recorded":!e.clip.is_empty(),
                    "clip":ready.then_some(&e.clip),"offset":(e.offset-2.).max(0.)})
            }).collect());
                return Ok(data);
            }
        };
        Ok(json!({"id":id}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loopback_access_requires_local_host_and_no_proxy() {
        let mut h = HeaderMap::new();
        let addr = "127.0.0.1:3210".parse().unwrap();
        let h2 = "https://127.0.0.1:8000/api/analysis".parse().unwrap();
        assert!(local(addr, &h, &h2));
        assert!(!local(
            addr,
            &h,
            &"https://example.org/api/analysis".parse().unwrap()
        ));
        h.insert(header::HOST, "localhost:8000".parse().unwrap());
        assert!(local(addr, &h, &axum::http::Uri::default()));
        assert!(!local(
            "192.0.2.1:1234".parse().unwrap(),
            &h,
            &axum::http::Uri::default()
        ));
        h.insert("x-forwarded-for", "192.0.2.2".parse().unwrap());
        assert!(!local(addr, &h, &axum::http::Uri::default()));
        h.remove("x-forwarded-for");
        h.insert(header::HOST, "example.org".parse().unwrap());
        assert!(!local(addr, &h, &axum::http::Uri::default()));
    }

    #[tokio::test]
    #[ignore = "Isolated browser fixture. Supply MONITOR_WEB_FIXTURE with test.jpg and testpattern.mp4"]
    async fn analysis_browser_fixture() -> Result<()> {
        let samples = PathBuf::from(std::env::var_os("MONITOR_WEB_FIXTURE").unwrap());
        let dir = tempfile::tempdir()?;
        let data = dir.path().to_owned();
        host::init(data.clone())?;
        let jpeg = std::fs::read(samples.join("test.jpg"))?;
        let video = data.join("sample.mp4");
        std::fs::copy(samples.join("testpattern.mp4"), &video)?;
        {
            let db = ai::database(&host::path())?;
            let noon: i64 = db.query_row(
                "SELECT unixepoch('now','localtime','start of day','+12 hours','utc')*1000",
                [],
                |r| r.get(0),
            )?;
            for i in 1..=16 {
                let start = noon + i * 5000;
                db.execute("INSERT INTO events(id,start,last,score,clip,offset,photo) VALUES(?1,?2,?2+2000,0.87,'active:sample.mp4',3,?3)",(i,start,&jpeg))?;
                if i != 16 {
                    db.execute(
                        "INSERT INTO reid_v1 VALUES(?1,?2,0.98,X'')",
                        (i, if i == 15 { 15 } else { 1 }),
                    )?;
                }
            }
        }
        let settings = Settings {
            recording_root: data.clone(),
            ..Default::default()
        };
        let app = routes::<()>(Arc::new(RwLock::new(settings)), data)
            .route("/api/tray-icon", get(tray_icon))
            .route_service("/api/recordings/playback", ServeFile::new(video));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        eprintln!("FIXTURE http://{}/analysis", listener.local_addr()?);
        let stop = samples.join("web-fixture-stop");
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            for _ in 0..900 {
                if stop.exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        })
        .await?;
        Ok(())
    }
}
