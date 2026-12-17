use rusqlite::params;

use crate::*;

/// Content-addressed object store for chronicle HAMT nodes.
///
/// Nodes are stored by the BLAKE3/SHA256 hash of their serialized bytes.
/// Structural sharing means identical subtrees are stored only once.
pub(crate) struct ChronicleStore<'a> {
    db: &'a DbHandle,
}

impl<'a> ChronicleStore<'a> {
    pub(crate) fn new(db: &'a DbHandle) -> Self {
        Self { db }
    }

    pub(crate) fn migrate(&self) -> Result<(), EventError> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS chronicle_objects (
                hash TEXT PRIMARY KEY,
                data BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS bookmark_heads(
                project TEXT NOT NULL, bookmark TEXT NOT NULL, root TEXT,
                PRIMARY KEY(project,bookmark)
            )",
        )?;
        Ok(())
    }

    pub(crate) fn head(
        &self,
        project: &ProjectName,
        bookmark: &BookmarkName,
    ) -> Result<Option<ContentHash>, EventError> {
        match self.db.query_row(
            "SELECT root FROM bookmark_heads WHERE project=?1 AND bookmark=?2",
            params![project.as_str(), bookmark.as_str()],
            |r| r.get::<_, Option<String>>(0),
        ) {
            Ok(hash) => Ok(hash.map(ContentHash::new)),
            Err(DbError::NotFound) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) fn save_head(
        &self,
        project: &ProjectName,
        bookmark: &BookmarkName,
        root: Option<&ContentHash>,
    ) -> Result<(), EventError> {
        self.db.execute(
            "INSERT OR REPLACE INTO bookmark_heads(project,bookmark,root) VALUES (?1,?2,?3)",
            params![
                project.as_str(),
                bookmark.as_str(),
                root.map(ToString::to_string)
            ],
        )?;
        Ok(())
    }

    /// Store a ledger node, returning its content hash.
    /// If the hash already exists, this is a no-op (content-addressing = dedup).
    fn put(&self, node: &LedgerNode) -> Result<ContentHash, EventError> {
        let bytes = serde_json::to_vec(node)?;
        let hash = ContentHash::compute(&bytes);

        self.db.execute(
            "INSERT INTO chronicle_objects (hash, data) VALUES (?1, ?2) ON CONFLICT(hash) DO UPDATE SET data=excluded.data WHERE data<>excluded.data",
            params![hash.to_string(), bytes],
        )?;

        Ok(hash)
    }

    /// Retrieve a ledger node by its content hash.
    pub(crate) fn get(&self, hash: &ContentHash) -> Option<LedgerNode> {
        let bytes: Vec<u8> = self
            .db
            .query_row(
                "SELECT data FROM chronicle_objects WHERE hash = ?1",
                params![hash.to_string()],
                |row| row.get(0),
            )
            .ok()?;

        if ContentHash::compute(&bytes) != *hash {
            return None;
        }
        serde_json::from_slice(&bytes).ok()
    }

    /// Create a resolve closure for use with Ledger operations.
    pub(crate) fn resolver(&self) -> impl Fn(&ContentHash) -> Option<LedgerNode> + '_ {
        move |hash| self.get(hash)
    }

    /// Ledger callbacks cannot return errors. Retain any failure and discard
    /// the candidate root before publishing it or committing the transaction.
    pub(crate) fn insert(
        &self,
        root: Option<&ContentHash>,
        event: &StoredEvent,
    ) -> Result<ContentHash, EventError> {
        let error = std::cell::Cell::new(None);
        let next = Ledger::record(
            root,
            &event.id,
            ContentHash::compute(&serde_json::to_vec(&event.data)?),
            &|hash| {
                let node = self.get(hash);
                if node.is_none() {
                    error.set(Some(EventError::Import(format!(
                        "missing chronicle node {hash}"
                    ))));
                }
                node
            },
            &|node| match self.put(node) {
                Ok(hash) => hash,
                Err(e) => {
                    error.set(Some(e));
                    ContentHash::default()
                }
            },
        );
        match error.into_inner() {
            Some(e) => Err(e),
            None => Ok(next),
        }
    }
}
