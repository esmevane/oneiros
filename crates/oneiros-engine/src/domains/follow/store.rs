use rusqlite::params;

use crate::*;

/// Projection store for the `follows` table. Listens to the follow
/// lifecycle events that live on `BookmarkEvents`: `BookmarkFollowed`,
/// `BookmarkCollected`, `BookmarkUnfollowed`. `BookmarkShared` doesn't
/// touch the follows table — it's only recorded for audit.
pub(crate) struct FollowStore<'a> {
    conn: &'a DbHandle,
}

impl<'a> FollowStore<'a> {
    pub(crate) fn new(conn: &'a DbHandle) -> Self {
        Self { conn }
    }

    pub(crate) fn handle(&self, event: &StoredEvent) -> Result<(), EventError> {
        if let Event::Known(Events::Bookmark(bookmark_event)) = &event.data {
            match bookmark_event {
                BookmarkEvents::BookmarkFollowed(followed) => {
                    let current = followed.current()?;
                    self.create_record(&current)?;
                }
                BookmarkEvents::BookmarkCollected(collected) => {
                    let current = collected.current()?;
                    self.advance_checkpoint(&current)?;
                }
                BookmarkEvents::BookmarkUnfollowed(unfollowed) => {
                    let current = unfollowed.current()?;
                    self.delete_record(current.follow_id)?;
                }
                BookmarkEvents::BookmarkCreated(_)
                | BookmarkEvents::BookmarkForked(_)
                | BookmarkEvents::BookmarkSwitched(_)
                | BookmarkEvents::BookmarkMerged(_)
                | BookmarkEvents::BookmarkShared(_) => {}
            }
        }
        Ok(())
    }

    pub(crate) fn reset(&self) -> Result<(), EventError> {
        self.conn.execute("delete from follows", [])?;
        Ok(())
    }

    pub(crate) fn migrate(&self) -> Result<(), EventError> {
        self.conn.execute_batch(
            "create table if not exists follows (
                id text primary key,
                project text not null,
                bookmark text not null,
                source text not null,
                checkpoint text not null,
                created_at text not null default '',
                unique(project, bookmark)
            )",
        )?;
        Ok(())
    }

    fn create_record(&self, follow: &BookmarkFollowedV1) -> Result<(), EventError> {
        let source_json = serde_json::to_string(&follow.source)?;
        let checkpoint_json = serde_json::to_string(&follow.checkpoint)?;

        self.conn.execute(
            "insert or replace into follows (
                id, project, bookmark, source, checkpoint, created_at
             )
             values (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                follow.id.to_string(),
                follow.project.to_string(),
                follow.bookmark.to_string(),
                source_json,
                checkpoint_json,
                follow.created_at.as_string(),
            ],
        )?;
        Ok(())
    }

    fn advance_checkpoint(&self, collected: &BookmarkCollectedV2) -> Result<(), EventError> {
        let Some(id) = collected.receipt.follow() else {
            return Ok(());
        };
        let checkpoint_json = serde_json::to_string(&collected.checkpoint)?;
        self.conn.execute(
            "update follows set checkpoint = ?1 where id = ?2",
            params![checkpoint_json, id.to_string()],
        )?;
        Ok(())
    }

    fn delete_record(&self, id: FollowId) -> Result<(), EventError> {
        self.conn
            .execute("delete from follows where id = ?1", params![id.to_string()])?;
        Ok(())
    }
}
