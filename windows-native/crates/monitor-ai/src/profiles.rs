use super::*;
use anyhow::{Context, ensure};
use rusqlite::{OptionalExtension, TransactionBehavior, params};

pub struct Profile {
    pub id: i64,
    pub name: String,
    pub events: usize,
    pub last: i64,
    pub photo: Vec<u8>,
}

pub enum Change {
    Name(i64, String),
    Merge { source: i64, target: i64 },
    Split { event: i64, source: i64 },
}
pub fn directory(path: &Path, page: usize) -> Result<(usize, Vec<Profile>)> {
    let db = database(path)?;
    let count = db.query_row("SELECT count(DISTINCT profile) FROM reid_v1", [], |r| {
        r.get(0)
    })?;
    let mut q=db.prepare("SELECT r.profile,coalesce(n.name,''),COUNT(*),MAX(e.last),
        coalesce((SELECT e2.photo FROM reid_v1 r2 JOIN events e2 ON e2.id=r2.event
        WHERE r2.profile=r.profile AND length(e2.photo)>0
        ORDER BY EXISTS(SELECT 1 FROM face_v1 f WHERE f.event=r2.event) DESC,e2.start DESC LIMIT 1),X'')
        FROM reid_v1 r JOIN events e ON e.id=r.event LEFT JOIN profile_names n ON n.profile=r.profile
        GROUP BY r.profile ORDER BY r.profile DESC LIMIT 12 OFFSET ?")?;
    let entries = q
        .query_map([page * 12], |r| {
            Ok(Profile {
                id: r.get(0)?,
                name: r.get(1)?,
                events: r.get(2)?,
                last: r.get(3)?,
                photo: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok((count, entries))
}
pub fn change(path: &Path, op: Change) -> Result<i64> {
    let mut db = database(path)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let count = |id: i64| {
        tx.query_row("SELECT count(*) FROM reid_v1 WHERE profile=?", [id], |r| {
            r.get::<_, usize>(0)
        })
    };
    let id = match op {
        Change::Name(id, name) => {
            let name = name.trim();
            ensure!(
                name.chars().count() <= 32 && !name.chars().any(char::is_control),
                "姓名最多 32 个字符，不支持换行"
            );
            ensure!(count(id)? > 0, "该人物已不存在");
            tx.execute(
                "INSERT OR REPLACE INTO profile_names(profile,name) VALUES(?,?)",
                params![id, name],
            )?;
            id
        }
        Change::Merge { source, target } => {
            ensure!(
                source != target && count(source)? > 0 && count(target)? > 0,
                "请重新选择两个不同的现有人物"
            );
            tx.execute(
                "INSERT OR IGNORE INTO curated SELECT event FROM reid_v1 WHERE profile IN (?,?)",
                [source, target],
            )?;
            tx.execute(
                "UPDATE reid_v1 SET profile=?,similarity=0 WHERE profile=?",
                [target, source],
            )?;
            tx.execute("INSERT INTO profile_names(profile,name) SELECT ?1,name FROM profile_names WHERE profile=?2
                ON CONFLICT(profile) DO UPDATE SET name=excluded.name WHERE profile_names.name=''",[target,source])?;
            tx.execute("DELETE FROM profile_names WHERE profile=?", [source])?;
            target
        }
        Change::Split { event, source } => {
            let current=tx.query_row("SELECT coalesce(r.profile,0) FROM events e LEFT JOIN reid_v1 r ON r.event=e.id WHERE e.id=?",[event],|r|r.get::<_,i64>(0)).optional()?.context("事件已移除")?;
            ensure!(source == current, "分组已更新，请刷新后重试");
            ensure!(
                source == 0 || count(source)? > 1,
                "该人物仅有一条记录，无需拆分"
            );
            // Automatic profiles use the event id. Reserve a fresh number in that same sequence.
            tx.execute("UPDATE sqlite_sequence SET seq=MAX(seq,coalesce((SELECT MAX(profile) FROM reid_v1),0))+1 WHERE name='events'",[])?;
            let fresh: i64 = tx.query_row(
                "SELECT seq FROM sqlite_sequence WHERE name='events'",
                [],
                |r| r.get(0),
            )?;
            tx.execute("INSERT INTO reid_v1(event,profile,similarity,feature) VALUES(?,?,0,X'') ON CONFLICT(event) DO UPDATE SET profile=excluded.profile,similarity=0",[event,fresh])?;
            tx.execute("INSERT OR IGNORE INTO curated(event) VALUES(?)", [event])?;
            fresh
        }
    };
    tx.commit()?;
    Ok(id)
}
pub fn live(
    db: &Connection,
    people: &mut [Person],
) -> Result<std::collections::HashMap<i64, String>> {
    let mut names = std::collections::HashMap::new();
    let mut q=db.prepare_cached("SELECT r.profile,coalesce(n.name,'') FROM reid_v1 r LEFT JOIN profile_names n ON n.profile=r.profile WHERE r.event=?")?;
    for p in people {
        if let Some((id, name)) = q
            .query_row([p.id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?
        {
            p.profile = id;
            if !name.is_empty() {
                names.insert(id, name);
            }
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merge_and_split_preserve_media_and_live_mapping() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("test.db");
        let db = database(&path)?;
        for _ in 0..3 {
            db.execute("INSERT INTO events(start,last,score,clip,offset,photo) VALUES(1,10,0.9,'demo.mp4',3,X'12')",[])?;
            let id = db.last_insert_rowid();
            db.execute("INSERT INTO reid_v1 VALUES(?1,?1,0,X'AB')", [id])?;
            db.execute("INSERT INTO face_v1 VALUES(?,X'34',0.7)", [id])?;
        }
        change(&path, Change::Name(1, "小林".into()))?;
        change(&path, Change::Name(2, "旧备注".into()))?;
        change(
            &path,
            Change::Merge {
                source: 2,
                target: 1,
            },
        )?;
        ensure!(
            change(
                &path,
                Change::Merge {
                    source: 1,
                    target: 1
                }
            )
            .is_err()
        );
        ensure!(
            change(
                &path,
                Change::Merge {
                    source: 3,
                    target: 8
                }
            )
            .is_err()
        );
        let mut active = [Person {
            id: 2,
            ..Default::default()
        }];
        let labels = live(&db, &mut active)?;
        assert_eq!(labels[&1], "小林");
        assert_eq!(active[0].profile, 1);
        assert_eq!(browse(&path, &today(0), 0, Some(1))?.0, 2);
        let fresh = change(
            &path,
            Change::Split {
                event: 1,
                source: 1,
            },
        )?;
        assert_eq!(fresh, 4);
        assert!(
            change(
                &path,
                Change::Split {
                    event: 1,
                    source: 1
                }
            )
            .is_err()
        );
        let details = browse(&path, &today(0), 0, Some(fresh))?.1;
        assert!(details[0].name.is_empty() && details[0].manual);
        assert_eq!(details[0].photo, [18]);
        assert_eq!(details[0].clip, "demo.mp4");
        assert_eq!(details[0].face, Some(0.7));
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM reid_v1 WHERE feature=X'AB'",
                [],
                |r| r.get::<_, usize>(0)
            )?,
            3
        );
        db.execute("INSERT INTO events(start,last) VALUES(20,30)", [])?;
        assert_eq!(db.last_insert_rowid(), 5);
        assert_eq!(directory(&path, 0)?.0, 3);
        delete_event(&path, 2)?;
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM profile_names", [], |r| r
                .get::<_, usize>(0))?,
            0
        );
        Ok(())
    }
    #[test]
    fn ungrouped_visit_and_inheriting_name() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("test.db");
        let db = database(&path)?;
        db.execute(
            "INSERT INTO events(start,last,photo) VALUES(5,10,X''),(11,15,X'')",
            [],
        )?;
        let a = change(
            &path,
            Change::Split {
                event: 1,
                source: 0,
            },
        )?;
        let b = change(
            &path,
            Change::Split {
                event: 2,
                source: 0,
            },
        )?;
        change(&path, Change::Name(a, "小张".into()))?;
        change(
            &path,
            Change::Merge {
                source: a,
                target: b,
            },
        )?;
        assert_eq!(directory(&path, 0)?.1[0].name, "小张");
        change(&path, Change::Name(b, String::new()))?;
        assert!(directory(&path, 0)?.1[0].name.is_empty());
        Ok(())
    }
}
