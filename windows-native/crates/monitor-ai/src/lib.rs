pub mod host;
pub mod profiles;
use anyhow::Result;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::path::Path;
#[derive(Serialize, Deserialize, Debug, Default, Clone, Copy)]
pub struct Person {
    pub id: i64,
    #[serde(default)]
    pub profile: i64,
    #[serde(skip)]
    pub observed: bool,
    pub rect: [f32; 4],
    pub score: f32,
}
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct State {
    pub engine: String,
    #[serde(default)]
    pub reid: String,
    #[serde(default)]
    pub face: String,
    #[serde(default)]
    pub names: std::collections::HashMap<i64, String>,
    #[serde(default)]
    pub pose: String,
    pub ms: f32,
    pub people: Vec<Person>,
    pub error: String,
    #[serde(default)]
    pub fps: f32,
}
#[derive(Serialize, Deserialize)]
pub struct Header {
    pub time: i64,
    pub clip: String,
    pub len: usize,
    pub snapshots: bool,
    #[serde(default)]
    pub reid: bool,
    #[serde(default)]
    pub face: bool,
}
pub struct Event {
    pub id: i64,
    pub start: i64,
    pub end: i64,
    pub score: f32,
    pub clip: String,
    pub offset: f64,
    pub photo: Vec<u8>,
    pub profile: i64,
    pub similarity: f32,
    pub visits: usize,
    pub face: Option<f32>,
    pub name: String,
    pub manual: bool,
}
pub fn database(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(2))?;
    db.execute_batch("PRAGMA journal_mode=WAL;
    CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY AUTOINCREMENT,start INTEGER,last INTEGER,score REAL,clip TEXT,offset REAL,photo BLOB);
    CREATE TABLE IF NOT EXISTS event_clips(event INTEGER,clip TEXT,offset REAL,started INTEGER,last INTEGER,PRIMARY KEY(event,clip));
    CREATE INDEX IF NOT EXISTS by_clip ON event_clips(clip);
    CREATE TRIGGER IF NOT EXISTS remove_event_clips AFTER DELETE ON events BEGIN
        DELETE FROM event_clips WHERE event=OLD.id;
    END;
    CREATE INDEX IF NOT EXISTS events_start ON events(start);
    CREATE TABLE IF NOT EXISTS reid_v1(event INTEGER PRIMARY KEY,profile INTEGER NOT NULL,similarity REAL NOT NULL,feature BLOB NOT NULL);
    CREATE INDEX IF NOT EXISTS profile_events ON reid_v1(profile,event);
    CREATE TABLE IF NOT EXISTS profile_names(profile INTEGER PRIMARY KEY,name TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS curated(event INTEGER PRIMARY KEY);
    CREATE TRIGGER IF NOT EXISTS clean_profiles AFTER DELETE ON reid_v1 BEGIN
        DELETE FROM curated WHERE event=OLD.event;
        DELETE FROM profile_names WHERE profile=OLD.profile AND NOT EXISTS(SELECT 1 FROM reid_v1 WHERE profile=OLD.profile);
    END;
    CREATE TABLE IF NOT EXISTS face_v1(event INTEGER PRIMARY KEY,vector BLOB NOT NULL,score REAL NOT NULL);
    CREATE TRIGGER IF NOT EXISTS remove_face AFTER DELETE ON events BEGIN
        DELETE FROM face_v1 WHERE event=OLD.id;
    END;
    CREATE TRIGGER IF NOT EXISTS remove_reid AFTER DELETE ON events BEGIN
        DELETE FROM reid_v1 WHERE event=OLD.id;
    END;")?;
    Ok(db)
}
pub fn history(path: &Path, day: &str, page: usize) -> Result<(usize, Vec<Event>)> {
    browse(path, day, page, None)
}
fn day_bounds(day: &str) -> Result<(i64, i64)> {
    use chrono::{Local, NaiveDate};
    let date = NaiveDate::parse_from_str(day, "%Y-%m-%d")?;
    let midnight = |d: NaiveDate| -> Result<i64> {
        Ok(d.and_hms_opt(0, 0, 0)
            .and_then(|t| t.and_local_timezone(Local).earliest())
            .ok_or_else(|| anyhow::anyhow!("无效日期"))?
            .timestamp_millis())
    };
    let a = midnight(date)?;
    let b = midnight(date.succ_opt().ok_or_else(|| anyhow::anyhow!("无效日期"))?)?;
    Ok((a, b))
}

pub struct Visit {
    pub id: i64,
    pub start: i64,
    pub end: i64,
    pub clip: String,
    pub offset: f64,
    pub ready: bool,
}
pub struct DailyPerson {
    pub profile: i64,
    pub name: String,
    pub duration: i64,
    pub visits: Vec<Visit>,
}

// Group the whole day before pagination. Anonymous events have no shared identity.
pub fn daily_people(path: &Path, day: &str) -> Result<Vec<DailyPerson>> {
    daily_groups(&database(path)?, day)
}
fn daily_groups(db: &Connection, day: &str) -> Result<Vec<DailyPerson>> {
    let (a, b) = day_bounds(day)?;
    let mut q = db.prepare(
        "SELECT e.id,e.start,e.last,e.clip,e.offset,coalesce(r.profile,0),coalesce(n.name,'')
        FROM events e LEFT JOIN reid_v1 r ON r.event=e.id
        LEFT JOIN profile_names n ON n.profile=r.profile
        WHERE e.last>=?1 AND e.start<?2 ORDER BY e.start,e.id",
    )?;
    let mut rows = q.query([a, b])?;
    let mut groups = std::collections::BTreeMap::new();
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let profile: i64 = r.get(5)?;
        let key = if profile > 0 { profile } else { -id };
        let start = r.get::<_, i64>(1)?.max(a);
        let end = r.get::<_, i64>(2)?.min(b).max(start);
        let (group, until) = groups.entry(key).or_insert((
            DailyPerson {
                profile,
                name: r.get(6)?,
                duration: 0,
                visits: vec![],
            },
            a,
        ));
        // Count overlapping detections once and exclude gaps between visits.
        group.duration += (end - start.max(*until)).max(0);
        *until = end.max(*until);
        group.visits.push(Visit {
            id,
            start,
            end,
            clip: r.get(3)?,
            offset: r.get(4)?,
            ready: false,
        });
    }
    let mut people: Vec<_> = groups.into_values().collect();
    people.sort_by_key(|(g, end)| std::cmp::Reverse((*end, g.profile)));
    Ok(people
        .into_iter()
        .map(|(mut g, _)| {
            g.visits.reverse();
            g
        })
        .collect())
}

const EVENT_SELECT:&str="SELECT e.id,e.start,e.last,e.score,e.clip,e.offset,e.photo,
        coalesce(r.profile,0),coalesce(r.similarity,0),
        (SELECT count(*) FROM reid_v1 rr WHERE rr.profile=r.profile), (SELECT score FROM face_v1 WHERE event=e.id),
        coalesce((SELECT name FROM profile_names WHERE profile=r.profile),''), EXISTS(SELECT 1 FROM curated WHERE event=e.id)
        FROM events e LEFT JOIN reid_v1 r ON r.event=e.id";
fn read_event(r: &rusqlite::Row<'_>) -> rusqlite::Result<Event> {
    Ok(Event {
        id: r.get(0)?,
        start: r.get(1)?,
        end: r.get(2)?,
        score: r.get(3)?,
        clip: r.get(4)?,
        offset: r.get(5)?,
        photo: r.get(6)?,
        profile: r.get(7)?,
        similarity: r.get(8)?,
        visits: r.get(9)?,
        face: r.get(10)?,
        name: r.get(11)?,
        manual: r.get(12)?,
    })
}

pub struct GroupHeader {
    pub count: usize,
    pub first: i64,
    pub last: i64,
    pub duration: i64,
    pub detail: Option<usize>,
}
#[derive(Default)]
pub struct EventPage {
    pub count: usize,
    pub page: usize,
    pub headers: std::collections::HashMap<i64, GroupHeader>,
    pub events: Vec<Event>,
}

// Keep thumbnails out of the full-day scan. Only fetch the visible covers and
// the requested detail page, all from one read snapshot.
pub fn grouped_events(
    path: &Path,
    day: &str,
    page: usize,
    expanded: Option<(i64, usize)>,
) -> Result<EventPage> {
    let mut db = database(path)?;
    let tx = db.transaction()?;
    let groups = daily_groups(&tx, day)?;
    let page = page.min(groups.len().saturating_sub(1) / 12);
    let mut result = EventPage {
        count: groups.len(),
        page,
        ..Default::default()
    };
    let mut query = tx.prepare(&format!("{EVENT_SELECT} WHERE e.id=?1"))?;
    for g in groups.into_iter().skip(page * 12).take(12) {
        let count = g.visits.len();
        let detail = expanded
            .filter(|(id, _)| *id == g.profile && count > 1)
            .map(|(_, n)| n.min((count - 1) / 12));
        let start = detail.unwrap_or(0) * 12;
        if count > 1 {
            result.headers.insert(
                g.visits[start].id,
                GroupHeader {
                    count,
                    first: g.visits[count - 1].start,
                    last: g.visits.iter().map(|v| v.end).max().unwrap(),
                    duration: g.duration,
                    detail,
                },
            );
        }
        for visit in g
            .visits
            .iter()
            .skip(start)
            .take(if detail.is_some() { 12 } else { 1 })
        {
            let mut event = query.query_row([visit.id], read_event)?;
            event.start = visit.start;
            event.end = visit.end;
            result.events.push(event);
        }
    }
    Ok(result)
}

pub fn browse(
    path: &Path,
    day: &str,
    page: usize,
    profile: Option<i64>,
) -> Result<(usize, Vec<Event>)> {
    let (a, b) = day_bounds(day)?;
    let db = database(path)?;
    let count = if let Some(id) = profile {
        db.query_row("SELECT count(*) FROM reid_v1 WHERE profile=?", [id], |r| {
            r.get(0)
        })?
    } else {
        db.query_row(
            "SELECT count(*) FROM events WHERE last>=? AND start<?",
            [a, b],
            |r| r.get(0),
        )?
    };
    let filter = if profile.is_some() {
        "r.profile=?1"
    } else {
        "e.last>=?1 AND e.start<?2"
    };
    let sql =
        format!("{EVENT_SELECT} WHERE {filter} ORDER BY e.start DESC,e.id DESC LIMIT 12 OFFSET ?3");
    let mut q = db.prepare(&sql)?;
    let rows = q
        .query_map([profile.unwrap_or(a), b, (page * 12) as i64], read_event)?
        .collect::<rusqlite::Result<_>>()?;
    Ok((count, rows))
}
pub fn marks(path: &Path, clip: &str) -> Result<Vec<(f64, f64)>> {
    let db = database(path)?;
    let mut s = db.prepare(
        "SELECT offset,offset+(last-started)/1000.0 FROM event_clips WHERE clip=?1
        UNION ALL SELECT offset,offset+(last-start)/1000.0 FROM events WHERE clip=?1
        AND NOT EXISTS(SELECT 1 FROM event_clips WHERE event=events.id)
        ORDER BY offset LIMIT 2000",
    )?;
    Ok(s.query_map([clip], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}
pub fn delete_event(path: &Path, id: i64) -> Result<()> {
    let db = database(path)?;
    db.execute_batch("PRAGMA secure_delete=ON")?;
    anyhow::ensure!(
        db.execute("DELETE FROM events WHERE id=?", [id])? == 1,
        "事件已不存在"
    );
    Ok(())
}
pub fn purge(db: &Connection, now: i64) -> Result<()> {
    db.execute("DELETE FROM events WHERE last<? OR id IN (SELECT id FROM events ORDER BY id DESC LIMIT -1 OFFSET 10000)",[now-7*86400000])?;
    Ok(())
}
pub fn date(ms: i64, fmt: &str) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|t| t.with_timezone(&chrono::Local).format(fmt).to_string())
        .unwrap_or_default()
}
pub fn today(days: i64) -> String {
    (chrono::Local::now().date_naive() - chrono::Duration::days(days)).to_string()
}
