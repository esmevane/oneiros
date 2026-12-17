//! `ProjectImportActor` — singleton that handles foreign event ingestion
//! for any project. Insert-or-ignore into events.db keyed on event id,
//! then emit the same downstream messages as a local append.
//!
//! Stateless across messages: the scope on each `ImportEvent` opens
//! the correct events.db. Receives the full `ProjectMessage`; handles
//! the import variants and no-ops the rest.

use tokio::sync::mpsc;

use crate::*;

#[derive(Clone)]
pub(crate) struct ProjectImportMailbox {
    tx: mpsc::UnboundedSender<ProjectMessage>,
}

impl ProjectImportMailbox {
    pub(crate) fn open() -> (Self, ProjectImportInbox) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, ProjectImportInbox { rx })
    }

    pub(crate) fn tell(&self, message: ProjectMessage) {
        if let Err(error) = self.tx.send(message) {
            tracing::warn!(error = %error, "project import: receiver closed; message dropped");
        }
    }
}

pub(crate) struct ProjectImportInbox {
    rx: mpsc::UnboundedReceiver<ProjectMessage>,
}

impl ProjectImportInbox {
    pub(crate) async fn recv(&mut self) -> Option<ProjectMessage> {
        self.rx.recv().await
    }
}

pub(crate) struct ProjectImportActor {
    mailbox: Mailbox,
}

impl ProjectImportActor {
    pub(crate) fn spawn(inbox: ProjectImportInbox, mailbox: Mailbox) {
        tokio::spawn(Self { mailbox }.run(inbox));
    }

    async fn run(self, mut inbox: ProjectImportInbox) {
        while let Some(message) = inbox.recv().await {
            if let ProjectMessage::ImportEvent(import) = message
                && let Err(error) = self.import(import).await
            {
                tracing::error!(?error, "project import: ingest failed");
            }
        }
    }

    async fn import(&self, import: ImportProjectEvent) -> Result<(), EventError> {
        let ImportProjectEvent { scope, stored } = import;
        Membership::prepare(scope.databases(), &scope.project().name).await?;
        let db = scope.project_log().await?;
        let log = EventLog::new(&db);
        Membership::transaction(&db, || {
            log.import(&stored)?;
            log.admit(scope.bookmark().id, stored.id)
        })?;
        drop(db);

        self.mailbox.tell(BookmarkMessage::from(
            ApplyBookmarkProjection::builder()
                .scope(scope.clone())
                .stored(stored.clone())
                .build(),
        ));
        self.mailbox.tell(BookmarkMessage::from(
            RecordBookmarkChronicle::builder()
                .scope(scope)
                .stored(stored)
                .build(),
        ));

        Ok(())
    }
}
