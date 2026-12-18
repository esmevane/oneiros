//! Versioning workflow — bookmark, switch, and merge the working canon.
//!
//! Bookmarks name timelines within a project's canon. Creating a bookmark
//! forks the current state. Switching changes which timeline queries read
//! from. Merging combines two timelines into one.
//!
//! This test describes the destination: a project where the read path is
//! bookmark-aware. It will fail until the query layer reads from the
//! active bookmark's canon instead of (or in addition to) SQLite.

use crate::tests::harness::TestApp;
use crate::*;

#[tokio::test]
async fn branch_switch_and_merge() -> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::new()
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;

    let client = app.client();

    app.command("continuity emerge thinker process").await?;
    app.command("cognition add thinker.process observation 'thought on main'")
        .await?;

    // Confirm baseline: one agent, one cognition
    match client
        .cognition()
        .list(
            &ListCognitions::builder_v1()
                .agent(AgentName::new("thinker.process"))
                .build()
                .into(),
        )
        .await?
    {
        CognitionResponse::Cognitions(CognitionsResponse::V1(cogs)) => {
            assert_eq!(cogs.items.len(), 1)
        }
        other => panic!("expected 1 cognition on main, got {other:?}"),
    }

    app.command("bookmark create experiment").await?;

    // Add a cognition on the experiment branch
    app.command("cognition add thinker.process observation 'thought on experiment'")
        .await?;

    // Experiment should have both cognitions
    match client
        .cognition()
        .list(
            &ListCognitions::builder_v1()
                .agent(AgentName::new("thinker.process"))
                .build()
                .into(),
        )
        .await?
    {
        CognitionResponse::Cognitions(CognitionsResponse::V1(cogs)) => {
            assert_eq!(
                cogs.items.len(),
                2,
                "experiment branch should have 2 cognitions"
            )
        }
        other => panic!("expected 2 cognitions on experiment, got {other:?}"),
    }

    app.command("bookmark switch main").await?;

    // Main should still have only the original cognition
    match client
        .cognition()
        .list(
            &ListCognitions::builder_v1()
                .agent(AgentName::new("thinker.process"))
                .build()
                .into(),
        )
        .await?
    {
        CognitionResponse::Cognitions(CognitionsResponse::V1(cogs)) => {
            assert_eq!(
                cogs.items.len(),
                1,
                "main branch should still have 1 cognition"
            )
        }
        other => panic!("expected 1 cognition on main after switch, got {other:?}"),
    }

    app.command("bookmark switch experiment").await?;

    match client
        .cognition()
        .list(
            &ListCognitions::builder_v1()
                .agent(AgentName::new("thinker.process"))
                .build()
                .into(),
        )
        .await?
    {
        CognitionResponse::Cognitions(CognitionsResponse::V1(cogs)) => assert_eq!(
            cogs.items.len(),
            2,
            "experiment should still have 2 cognitions after round-trip"
        ),
        other => panic!("expected 2 cognitions on experiment after round-trip, got {other:?}"),
    }

    app.command("bookmark switch main").await?;
    app.command("bookmark merge experiment").await?;

    // Main should now have everything from both branches
    match client
        .cognition()
        .list(
            &ListCognitions::builder_v1()
                .agent(AgentName::new("thinker.process"))
                .build()
                .into(),
        )
        .await?
    {
        CognitionResponse::Cognitions(CognitionsResponse::V1(cogs)) => {
            assert_eq!(
                cogs.items.len(),
                2,
                "main should have 2 cognitions after merge"
            )
        }
        other => panic!("expected 2 cognitions on main after merge, got {other:?}"),
    }

    Ok(())
}

/// A fresh project — one with no forks, no merges, nothing but project create —
/// should still show its `main` bookmark in `bookmark list`. This locks in
/// the "nothing implicit" rule: the default main bookmark exists via an
/// explicit `BookmarkCreated` event emitted at project create, not as an
/// implicit fallback from `CanonIndex::default`.
#[tokio::test]
async fn fresh_project_lists_main_bookmark() -> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::new()
        .await?
        .init_host()
        .await?
        .init_project()
        .await?;

    let client = app.client();

    match client
        .bookmark()
        .list(&ListBookmarks::builder_v1().build().into())
        .await?
    {
        BookmarkResponse::Bookmarks(listed) => {
            assert_eq!(
                listed.len(),
                1,
                "fresh project should have exactly one bookmark entry"
            );
            assert_eq!(
                listed.items[0].name,
                BookmarkName::main(),
                "the sole bookmark should be `main`"
            );
        }
        other => panic!("expected Bookmarks response, got {other:?}"),
    }

    Ok(())
}

/// Merging into a fork must union the two chronicles, not reload the log.
///
/// `branch_switch_and_merge` above only ever diverges in one direction: it
/// forks `experiment`, then adds to `experiment`. At every assertion point
/// a bookmark's correct contents happen to equal the entire log, so a
/// reconstruction that unions chronicles and one that reloads everything
/// produce the same answer — that test cannot tell the two apart.
///
/// This test diverges the *parent* after forking, which is the only
/// arrangement where they disagree. `alt` and `side` both fork before
/// `main` gains its second thought, so merging `side` into `alt` adds
/// nothing: `alt` must still hold only the pre-fork thought. `merge`
/// resolves its target from the server's active bookmark and then calls
/// `replay_bookmark`, which rebuilds from `EventLog::attached(..).load_all()`
/// — so the union it just computed is discarded and `alt` absorbs the event
/// it never witnessed.
///
/// Assertions are on content, not count: a cardinality check cannot tell a
/// correctly-scoped bookmark from a contaminated one holding the same
/// number of rows.
#[tokio::test]
async fn merging_into_a_fork_keeps_the_parents_later_events_out()
-> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::new()
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;

    app.commands(&[
        "continuity emerge thinker process",
        r#"cognition add thinker.process observation "witnessed before the fork""#,
        // `bookmark create` forks from the active bookmark and switches to it.
        // Both forks are taken while main holds only the thought above.
        "bookmark create alt",
        "bookmark switch main",
        "bookmark create side",
        "bookmark switch main",
        // main diverges *after* both forks — neither witnessed this.
        r#"cognition add thinker.process observation "main diverged after the fork""#,
        "bookmark switch alt",
    ])
    .await?;

    let listing = || {
        ListCognitions::builder_v1()
            .agent(AgentName::new("thinker.process"))
            .build()
            .into()
    };

    assert_eq!(
        app.testable().cognitions(listing()).await?,
        ["witnessed before the fork"],
        "alt holds only what it witnessed before diverging from main"
    );

    // `side` forked from the same point and gained nothing, so the union of
    // alt's and side's event sets is alt's own set.
    app.command("bookmark merge side").await?;

    assert_eq!(
        app.testable().cognitions(listing()).await?,
        ["witnessed before the fork"],
        "merge discarded the chronicle union and reloaded the whole log, \
         so alt absorbed main's post-fork event"
    );

    Ok(())
}

#[tokio::test]
async fn restart_preserves_divergence_and_the_exact_merge_cut()
-> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::with_data_dir(tempfile::tempdir()?)
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;
    app.commands(&[
        "continuity emerge thinker process",
        "bookmark create alt",
        "cognition add thinker.process observation shared",
        "bookmark switch main",
        "cognition add thinker.process observation private",
    ])
    .await?;
    let app = app.restart().await?;
    let listing = || {
        ListCognitions::builder_v1()
            .agent(AgentName::new("thinker.process"))
            .build()
            .into()
    };
    assert_eq!(app.testable().cognitions(listing()).await?, ["private"]);
    app.command("bookmark switch alt").await?;
    assert_eq!(app.testable().cognitions(listing()).await?, ["shared"]);
    app.commands(&[
        "bookmark switch main",
        "bookmark merge alt",
        "bookmark switch alt",
        "cognition add thinker.process observation later",
    ])
    .await?;
    let app = app.restart().await?;
    assert_eq!(
        app.testable().cognitions(listing()).await?,
        ["private", "shared"]
    );
    app.command("bookmark switch alt").await?;
    assert_eq!(
        app.testable().cognitions(listing()).await?,
        ["later", "shared"]
    );
    Ok(())
}

#[tokio::test]
async fn scoped_fork_keeps_only_the_selected_events_after_restart()
-> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::with_data_dir(tempfile::tempdir()?)
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;
    app.commands(&[
        "agent create gov process",
        "cognition add gov.process observation excluded",
        "cognition add gov.process reflection included",
        r#"slice create reflections "agent(gov.process) & texture(reflection)""#,
        "bookmark create snapshot --from-slice reflections",
    ])
    .await?;
    let app = app.restart().await?;
    app.command("bookmark switch snapshot").await?;
    // The lens selects cognition events and excludes the agent creation event.
    let listing = ListCognitions::builder_v1().build().into();
    assert_eq!(app.testable().cognitions(listing).await?, ["included"]);
    Ok(())
}

#[tokio::test]
async fn replay_twice_preserves_the_same_ids_and_head() -> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::with_data_dir(tempfile::tempdir()?)
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;
    app.commands(&[
        "bookmark create alt",
        "agent create hidden process",
        "bookmark switch main",
    ])
    .await?;
    let app = app.restart().await?;
    let config = app.config();
    let databases = Databases::new(config.clone());
    let expected = Membership::resolve(&databases, &config.project, &config.bookmark).await?;
    assert!(!expected.0.is_empty());
    let root = {
        let db = databases.host().await?;
        ChronicleStore::new(&db)
            .head(&config.project, &config.bookmark)?
            .unwrap()
    };
    for _ in 0..2 {
        app.command("project replay").await?;
        let db = databases
            .bookmark(&config.project, &config.bookmark)
            .await?;
        assert_eq!(
            db.query_row("SELECT count(*) FROM projected_events", [], |r| r
                .get::<_, usize>(0))?,
            expected.0.len()
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM agents WHERE name='hidden.process'",
                [],
                |r| r.get::<_, usize>(0)
            )?,
            0
        );
        let host = databases.host().await?;
        assert_eq!(
            ChronicleStore::new(&host)
                .head(&config.project, &config.bookmark)?
                .unwrap(),
            root
        );
    }
    Ok(())
}

#[tokio::test]
async fn legacy_bookmarks_freeze_their_baseline_only_once()
-> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::with_data_dir(tempfile::tempdir()?)
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;
    app.commands(&[
        "agent create gov process",
        "bookmark create old",
        "bookmark switch main",
        "cognition add gov.process observation legacy",
    ])
    .await?;
    {
        let db = Databases::new(app.config().clone())
            .project_log(&app.config().project)
            .await?;
        db.execute_batch("DROP TABLE bookmark_admissions")?;
    }
    let app = app.restart().await?;
    app.command("cognition add gov.process observation new")
        .await?;
    let app = app.restart().await?;
    app.command("bookmark switch old").await?;
    assert_eq!(
        app.testable()
            .cognitions(ListCognitions::builder_v1().build().into())
            .await?,
        ["legacy"]
    );
    Ok(())
}

#[tokio::test]
async fn collect_keeps_the_ticket_scope_after_restart() -> Result<(), Box<dyn core::error::Error>> {
    let alice = TestApp::new()
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;
    alice
        .commands(&[
            "agent create gov process",
            "cognition add gov.process observation public",
            "bookmark create shared",
            "bookmark switch main",
            "cognition add gov.process observation private",
        ])
        .await?;
    let link = alice.command("bookmark share shared").await?;
    let bob = TestApp::with_data_dir(tempfile::tempdir()?)
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;
    bob.commands(&[
        &format!("bookmark follow {} --name alice", link.prompt()),
        "bookmark collect alice",
    ])
    .await?;
    let bob = bob.restart().await?;
    bob.command("bookmark switch alice").await?;
    assert_eq!(
        bob.testable()
            .cognitions(ListCognitions::builder_v1().build().into())
            .await?,
        ["public"]
    );
    Ok(())
}

#[tokio::test]
async fn submit_and_direct_collect_preserve_named_membership_across_restart()
-> Result<(), Box<dyn core::error::Error>> {
    let remote = TestApp::with_data_dir(tempfile::tempdir()?)
        .await?
        .init_host()
        .await?
        .init_project()
        .await?;
    let local = TestApp::with_data_dir(tempfile::tempdir()?)
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;
    let link = remote.command("project share test").await?;
    local
        .commands(&[
            &format!("peer add \"{}\" --name team", link.prompt().trim()),
            "agent create gov process",
            "cognition add gov.process observation sent",
            "bookmark create draft",
            "bookmark switch main",
            "cognition add gov.process observation private",
            "bookmark submit team draft --as inbox",
            "bookmark collect inbox --from team --as review",
        ])
        .await?;
    let remote = remote.restart().await?;
    let local = local.restart().await?;
    remote.command("bookmark switch inbox").await?;
    local.command("bookmark switch review").await?;
    assert_eq!(
        remote
            .testable()
            .cognitions(ListCognitions::builder_v1().build().into())
            .await?,
        ["sent"]
    );
    assert_eq!(
        local
            .testable()
            .cognitions(ListCognitions::builder_v1().build().into())
            .await?,
        ["sent"]
    );
    Ok(())
}

#[tokio::test]
async fn losing_the_chronicle_cache_preserves_a_replaced_bookmarks_exact_cut()
-> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::with_data_dir(tempfile::tempdir()?)
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;
    app.commands(&[
        "agent create gov process",
        "cognition add gov.process observation visible",
        "cognition add gov.process reflection private",
        "bookmark create published",
        "cognition add gov.process observation obsolete",
        "bookmark switch main",
        r#"slice create observations "agent(gov.process) & texture(observation)""#,
        "bookmark create published --from-slice observations",
        "bookmark switch main",
        "cognition add gov.process observation later",
    ])
    .await?;
    let app = app.restart().await?;
    let published = BookmarkName::new("published");
    let before = {
        let config = app.config();
        let host = Databases::new(config.clone()).host().await?;
        let root = ChronicleStore::new(&host)
            .head(&config.project, &published)?
            .unwrap();
        host.execute_batch("DELETE FROM bookmark_heads; DELETE FROM chronicle_objects")?;
        root
    };
    let app = app.restart().await?;
    app.command("bookmark switch published").await?;
    assert_eq!(
        app.testable()
            .cognitions(ListCognitions::builder_v1().build().into())
            .await?,
        ["visible"]
    );
    let config = app.config();
    let host = Databases::new(config.clone()).host().await?;
    assert_eq!(
        ChronicleStore::new(&host)
            .head(&config.project, &published)?
            .unwrap(),
        before
    );
    Ok(())
}
