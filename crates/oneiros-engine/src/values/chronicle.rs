use std::sync::{Arc, Mutex};

use crate::*;

/// A bookmark's record of witnessed events.
///
/// Wraps a ledger root hash — the HAMT pointer that identifies
/// which events this bookmark has seen. Shared via Arc<Mutex> so
/// multiple ProjectLogs (per-request) can chronicle events
/// into the same bookmark.
///
/// Forking snapshots the root (free structural sharing).
/// Diffing two chronicles produces the minimal set of event
/// changes between them.
#[derive(Clone, Debug)]
pub(crate) struct Chronicle {
    root: Arc<Mutex<Option<ContentHash>>>,
}

impl Default for Chronicle {
    fn default() -> Self {
        Self::new()
    }
}

impl Chronicle {
    pub(crate) fn new() -> Self {
        Self {
            root: Arc::new(Mutex::new(None)),
        }
    }

    /// The current root hash, if any events have been recorded.
    pub(crate) fn root(&self) -> Result<Option<ContentHash>, EventError> {
        let guard = self
            .root
            .lock()
            .map_err(|e| EventError::Lock(e.to_string()))?;
        Ok(guard.clone())
    }

    /// Publish the in-memory pointer only after the nodes and head commit.
    pub(crate) fn append(
        &self,
        db: &DbHandle,
        project: &ProjectName,
        bookmark: &BookmarkName,
        event: &StoredEvent,
    ) -> Result<(), EventError> {
        let store = ChronicleStore::new(db);
        let mut guard = self
            .root
            .lock()
            .map_err(|e| EventError::Lock(e.to_string()))?;
        let next = Membership::transaction(db, || {
            let next = store.insert(guard.as_ref(), event)?;
            store.save_head(project, bookmark, Some(&next))?;
            Ok(next)
        })?;
        *guard = Some(next);
        Ok(())
    }

    #[cfg(test)]
    fn record(
        &self,
        event: &StoredEvent,
        resolve: &impl Fn(&ContentHash) -> Option<LedgerNode>,
        store: &impl Fn(&LedgerNode) -> ContentHash,
    ) -> Result<(), EventError> {
        let mut root = self
            .root
            .lock()
            .map_err(|e| EventError::Lock(e.to_string()))?;
        *root = Some(Ledger::record(
            root.as_ref(),
            &event.id,
            ContentHash::compute(&serde_json::to_vec(&event.data)?),
            resolve,
            store,
        ));
        Ok(())
    }

    /// Diff this chronicle against another.
    /// Returns changes needed to go from `self` to `other`.
    #[cfg(test)]
    pub(crate) async fn diff(
        &self,
        other: &Chronicle,
        resolve: &impl Fn(&ContentHash) -> Option<LedgerNode>,
    ) -> Result<Vec<LedgerChange>, EventError> {
        let self_root = self
            .root
            .lock()
            .map_err(|e| EventError::Lock(e.to_string()))?
            .clone();
        let other_root = other
            .root
            .lock()
            .map_err(|e| EventError::Lock(e.to_string()))?
            .clone();
        Ok(
            Ledger::diff(self_root.as_ref(), other_root.as_ref(), &|hash| {
                std::future::ready(resolve(hash))
            })
            .await,
        )
    }

    pub(crate) fn matches(
        store: &ChronicleStore<'_>,
        root: Option<&ContentHash>,
        events: &[StoredEvent],
    ) -> Result<bool, EventError> {
        let Some(root) = root else {
            return Ok(events.is_empty());
        };
        let entries = Ledger::collect_all_sync(root, &store.resolver());
        if entries.len() != events.len() || entries.is_empty() {
            return Ok(false);
        }
        for event in events {
            if entries.get(&event.id.to_string())
                != Some(&ContentHash::compute(&serde_json::to_vec(&event.data)?))
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(crate) async fn rebuild(
        &self,
        databases: &Databases,
        project: &ProjectName,
        name: &BookmarkName,
        ids: &EventSet,
    ) -> Result<(), EventError> {
        let events = {
            let db = databases.project_log(project).await?;
            ids.load(&EventLog::new(&db))?
        };
        let db = databases.host().await?;
        let store = ChronicleStore::new(&db);
        store.migrate()?;
        let cached = store.head(project, name)?;
        let root = if Self::matches(&store, cached.as_ref(), &events)? {
            cached
        } else {
            Membership::transaction(&db, || {
                let mut root = None;
                for event in &events {
                    root = Some(store.insert(root.as_ref(), event)?);
                }
                if !Self::matches(&store, root.as_ref(), &events)? {
                    return Err(EventError::Import(
                        "could not persist complete bookmark chronicle".into(),
                    ));
                }
                store.save_head(project, name, root.as_ref())?;
                Ok(root)
            })?
        };
        *self
            .root
            .lock()
            .map_err(|e| EventError::Lock(e.to_string()))? = root;
        Ok(())
    }

    /// Fork this chronicle — snapshots the current root hash.
    /// The forked chronicle is independent from this point forward,
    /// but shares all HAMT structure up to the fork point.
    #[cfg(test)]
    pub(crate) fn fork(&self) -> Result<Self, EventError> {
        let root = self
            .root
            .lock()
            .map_err(|e| EventError::Lock(e.to_string()))?
            .clone();
        Ok(Self {
            root: Arc::new(Mutex::new(root)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn memory_store() -> (
        impl Fn(&LedgerNode) -> ContentHash,
        impl Fn(&ContentHash) -> Option<LedgerNode>,
    ) {
        let store: Arc<Mutex<HashMap<String, LedgerNode>>> = Arc::new(Mutex::new(HashMap::new()));

        let store_write = store.clone();
        let put = move |node: &LedgerNode| {
            let bytes = serde_json::to_vec(node).unwrap();
            let hash = ContentHash::compute(&bytes);
            store_write
                .lock()
                .unwrap()
                .insert(hash.to_string(), node.clone());
            hash
        };

        let get = move |hash: &ContentHash| store.lock().unwrap().get(&hash.to_string()).cloned();

        (put, get)
    }

    fn test_event(seq: i64) -> StoredEvent {
        let cognition = Cognition::builder()
            .agent_id(AgentId::new())
            .texture("observation")
            .content(format!("thought {seq}"))
            .build();
        StoredEvent::builder()
            .id(EventId::new())
            .sequence(seq)
            .data(Event::Known(Events::Cognition(
                CognitionEvents::CognitionAdded(
                    CognitionAdded::builder_v1()
                        .cognition(cognition)
                        .build()
                        .into(),
                ),
            )))
            .source(Source::default())
            .created_at(Timestamp::now())
            .build()
    }

    #[tokio::test]
    async fn chronicle_records_and_diffs() {
        let (store, resolve) = memory_store();

        let main = Chronicle::new();
        let event1 = test_event(1);
        let event2 = test_event(2);

        main.record(&event1, &resolve, &store).unwrap();
        main.record(&event2, &resolve, &store).unwrap();

        let experiment = main.fork().unwrap();
        let event3 = test_event(3);
        experiment.record(&event3, &resolve, &store).unwrap();

        let changes = main.diff(&experiment, &resolve).await.unwrap();
        assert_eq!(changes.len(), 1);
        assert!(matches!(&changes[0], LedgerChange::Added(id) if *id == event3.id));

        let changes = experiment.diff(&main, &resolve).await.unwrap();
        assert_eq!(changes.len(), 1);
        assert!(matches!(&changes[0], LedgerChange::Removed(id) if *id == event3.id));
    }

    #[tokio::test]
    async fn fork_shares_structure() {
        let (store, resolve) = memory_store();

        let chronicle = Chronicle::new();
        chronicle.record(&test_event(1), &resolve, &store).unwrap();

        let forked = chronicle.fork().unwrap();
        assert_eq!(chronicle.root().unwrap(), forked.root().unwrap());

        let changes = chronicle.diff(&forked, &resolve).await.unwrap();
        assert!(changes.is_empty());
    }
}
