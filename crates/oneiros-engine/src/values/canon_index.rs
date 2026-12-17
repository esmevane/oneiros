use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use crate::*;

/// Recreating a named bookmark retires queued messages for the old ID.
#[derive(Default, PartialEq)]
pub(crate) enum BookmarkGeneration {
    #[default]
    Uninitialized,
    Current(BookmarkId),
}

/// A bookmark entry — a reducer pipeline paired with its chronicle.
#[derive(Clone)]
pub(crate) struct BookmarkEntry {
    pub(crate) pipeline: ReducerPipeline<ProjectCanon>,
    pub(crate) chronicle: Chronicle,
    /// Serialize replay against incremental updates to the same bookmark.
    pub(crate) updates: Arc<tokio::sync::RwLock<BookmarkGeneration>>,
}

impl Default for BookmarkEntry {
    fn default() -> Self {
        Self {
            pipeline: ReducerPipeline::project(),
            chronicle: Chronicle::new(),
            updates: Default::default(),
        }
    }
}

/// The runtime branching state for a single project.
///
/// Tracks which bookmarks exist (each with its own reducer pipeline
/// and chronicle) and which is currently active.
#[derive(Clone)]
pub(crate) struct Shelf {
    pub(crate) active: BookmarkName,
    pub(crate) branches: HashMap<BookmarkName, BookmarkEntry>,
}

impl Default for Shelf {
    fn default() -> Self {
        let mut branches = HashMap::new();
        branches.insert(BookmarkName::main(), BookmarkEntry::default());

        Self {
            active: BookmarkName::main(),
            branches,
        }
    }
}

/// A shared index of bookmark state, keyed by project name.
///
/// Shared across all request handlers via `ServerState`. Each project
/// gets a `Shelf` that tracks bookmarks and the active branch.
#[derive(Clone, Default)]
pub(crate) struct CanonIndex {
    projects: Arc<RwLock<HashMap<ProjectName, Shelf>>>,
}

impl CanonIndex {
    pub(crate) fn new() -> Self {
        Self {
            projects: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub(crate) fn bookmark_entry(
        &self,
        project: &ProjectName,
        bookmark: &BookmarkName,
    ) -> Result<BookmarkEntry, EventError> {
        let mut projects = self
            .projects
            .write()
            .map_err(|e| EventError::Lock(e.to_string()))?;
        Ok(projects
            .entry(project.clone())
            .or_default()
            .branches
            .entry(bookmark.clone())
            .or_default()
            .clone())
    }

    pub(crate) fn bookmark_chronicle(
        &self,
        project: &ProjectName,
        bookmark: &BookmarkName,
    ) -> Result<Chronicle, EventError> {
        Ok(self.bookmark_entry(project, bookmark)?.chronicle)
    }

    /// Get the active bookmark name for a project.
    pub(crate) fn active_bookmark(
        &self,
        project: &ProjectName,
    ) -> Result<BookmarkName, EventError> {
        let read = self
            .projects
            .read()
            .map_err(|e| EventError::Lock(e.to_string()))?;

        Ok(read
            .get(project)
            .map(|bc| bc.active.clone())
            .unwrap_or_else(BookmarkName::main))
    }

    /// Check whether a bookmark exists for a project.
    pub(crate) fn has_bookmark(
        &self,
        project: &ProjectName,
        bookmark: &BookmarkName,
    ) -> Result<bool, EventError> {
        let read = self
            .projects
            .read()
            .map_err(|e| EventError::Lock(e.to_string()))?;
        Ok(read
            .get(project)
            .map(|shelf| shelf.branches.contains_key(bookmark))
            .unwrap_or(false))
    }

    /// Get all bookmark names for a project.
    pub(crate) fn bookmark_names(
        &self,
        project: &ProjectName,
    ) -> Result<Vec<BookmarkName>, EventError> {
        let read = self
            .projects
            .read()
            .map_err(|e| EventError::Lock(e.to_string()))?;
        Ok(read
            .get(project)
            .map(|shelf| shelf.branches.keys().cloned().collect())
            .unwrap_or_default())
    }

    pub(crate) fn switch_project(
        &self,
        project: &ProjectName,
        bookmark: &BookmarkName,
    ) -> Result<(), EventError> {
        let mut write = self
            .projects
            .write()
            .map_err(|e| EventError::Lock(e.to_string()))?;

        if let Some(shelf) = write.get_mut(project) {
            shelf.active = bookmark.clone();
        }

        Ok(())
    }

    pub(crate) async fn rebuild(
        &self,
        databases: &Databases,
        project: &ProjectName,
        bookmark: &BookmarkName,
    ) -> Result<(), EventError> {
        let entry = self.bookmark_entry(project, bookmark)?;
        let mut generation = entry.updates.write().await;
        let (current, ids) = Membership::snapshot(databases, project, bookmark).await?;
        *generation = current;
        let db = databases.bookmark(project, bookmark).await?;
        let projections = Projections::project_with_pipeline(entry.pipeline);
        projections.migrate(&db)?;
        projections.replay_project(&db, &ids)?;
        drop(db);
        entry
            .chronicle
            .rebuild(databases, project, bookmark, &ids)
            .await
    }

    pub(crate) async fn hydrate_project(
        &self,
        config: &Config,
        databases: &Databases,
        name: &ProjectName,
    ) -> Result<(), EventError> {
        let mut project_config = config.clone();
        project_config.project = name.clone();
        if config.database.mode == DatabaseMode::File && !project_config.events_db_path().exists() {
            return Ok(());
        }
        let mut bookmarks = {
            let db = databases.host().await?;
            BookmarkStore::new(&db).list_for_project(name)?
        };
        if !bookmarks.contains(&BookmarkName::main()) {
            bookmarks.push(BookmarkName::main());
        }
        for bookmark in bookmarks {
            self.rebuild(databases, name, &bookmark).await?;
        }
        Ok(())
    }
}
