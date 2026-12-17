use crate::*;

/// The host log records structural cuts. Local admissions live beside the
/// content they admit, so a crash cannot separate an append from its target.
pub(crate) struct Membership;

impl Membership {
    pub(crate) async fn prepare(
        databases: &Databases,
        project: &ProjectName,
    ) -> Result<(), EventError> {
        let db = databases.project_log(project).await?;
        EventLog::new(&db).init()?;
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='bookmark_admissions')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(());
        }
        let mut destinations = Vec::new();
        if db.query_row("SELECT EXISTS(SELECT 1 FROM events)", [], |r| {
            r.get::<_, bool>(0)
        })? {
            let host = databases.host().await?;
            destinations = host.query_map(
                "SELECT id FROM bookmarks WHERE project=?1",
                [project.as_str()],
                |r| r.get::<_, String>(0),
            )?;
        }
        Self::transaction(&db, || {
            db.execute_batch(
                "CREATE TABLE IF NOT EXISTS bookmark_admissions (
                bookmark TEXT NOT NULL, event_id TEXT NOT NULL,
                PRIMARY KEY(bookmark,event_id)) WITHOUT ROWID",
            )?;
            for destination in destinations {
                db.execute(
                    "INSERT OR IGNORE INTO bookmark_admissions SELECT ?1,id FROM events",
                    [destination.as_str()],
                )?;
            }
            Ok(())
        })
    }

    pub(crate) fn transaction<T>(
        db: &DbHandle,
        write: impl FnOnce() -> Result<T, EventError>,
    ) -> Result<T, EventError> {
        // A bookmark connection has events.db attached. Reserve only the
        // database we write, or an unrelated log append can hit SQLITE_LOCKED.
        db.execute_batch("BEGIN")?;
        let result = write().and_then(|value| {
            db.execute_batch("COMMIT")?;
            Ok(value)
        });
        if result.is_err() {
            let _ = db.execute_batch("ROLLBACK");
        }
        result
    }

    pub(crate) async fn resolve(
        databases: &Databases,
        project: &ProjectName,
        name: &BookmarkName,
    ) -> Result<EventSet, EventError> {
        Ok(Self::snapshot(databases, project, name).await?.1)
    }

    pub(crate) async fn snapshot(
        databases: &Databases,
        project: &ProjectName,
        name: &BookmarkName,
    ) -> Result<(BookmarkGeneration, EventSet), EventError> {
        Self::prepare(databases, project).await?;
        let mut ids = EventSet::default();
        let mut destination = None;
        {
            let host = databases.host().await?;
            EventLog::new(&host).init()?;
            let records = host.query_map(
                "SELECT data FROM events WHERE event_type IN ('bookmark-created','bookmark-forked','bookmark-merged') ORDER BY rowid",
                [],
                |r| r.get::<_, String>(0),
            )?;
            for record in records {
                match serde_json::from_str::<BookmarkEvents>(&record)? {
                    BookmarkEvents::BookmarkCreated(BookmarkCreated::V1(created))
                        if &created.bookmark.project == project
                            && &created.bookmark.name == name =>
                    {
                        destination = Some(created.bookmark.id);
                        ids = EventSet::default();
                    }
                    BookmarkEvents::BookmarkForked(fork) => {
                        let fork = fork.into_current()?;
                        if &fork.bookmark.project != project || &fork.bookmark.name != name {
                            continue;
                        }
                        destination = Some(fork.bookmark.id);
                        ids = EventSet::default();
                        if let ForkScope::Full(set) | ForkScope::Selected(set) = fork.scope {
                            ids.0.extend(set.0);
                        }
                    }
                    BookmarkEvents::BookmarkMerged(BookmarkMerged::V2(merge))
                        if &merge.project == project && &merge.target == name =>
                    {
                        if let MergeCut::Added(set) = merge.cut {
                            ids.0.extend(set.0);
                        }
                    }
                    _ => {}
                }
            }
        }
        let Some(destination) = destination else {
            return Ok((BookmarkGeneration::Uninitialized, ids));
        };
        let db = databases.project_log(project).await?;
        for id in db.query_map(
            "SELECT event_id FROM bookmark_admissions WHERE bookmark=?1",
            [destination.to_string()],
            |r| r.get::<_, String>(0),
        )? {
            ids.0.insert(id.parse::<EventId>()?);
        }
        Ok((BookmarkGeneration::Current(destination), ids))
    }
}

impl EventSet {
    pub(crate) fn load(&self, log: &EventLog<'_>) -> Result<Vec<StoredEvent>, EventError> {
        let ids: Vec<_> = self.0.iter().copied().collect();
        let mut events = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(900) {
            events.extend(log.get_batch(chunk)?);
        }
        if events.len() != ids.len() {
            return Err(EventError::Import(
                "bookmark references missing or unreadable events".into(),
            ));
        }
        events.sort_by_key(|event| event.sequence);
        Ok(events)
    }
}
