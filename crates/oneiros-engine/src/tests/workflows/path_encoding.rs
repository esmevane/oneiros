//! Path encoding workflow — names survive the trip into a URL path.
//!
//! Names are free-form labels, and named routes carry them as path
//! segments (`/textures/{name}`, `/continuity/{agent}/dream`). Unencoded,
//! a name selects something other than what was asked for:
//!
//! - `a#b` — `#` starts a fragment, so the server sees `a`.
//! - `a?b` — `?` starts the query, so the server sees `a`.
//! - `a%41b` — `%41` decodes to `A`, so the server sees `aAb`.
//! - `a/b` — `/` adds a segment, so the request reaches no route.
//!
//! Each test asserts on what was stored or fetched, not just that the
//! command succeeded.

use crate::tests::harness::TestApp;
use crate::*;

#[tokio::test]
async fn texture_set_keeps_hash_in_name() -> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::new()
        .await?
        .init_host()
        .await?
        .init_project()
        .await?;
    app.command(r##"texture set "a#b" --description "Hashed""##)
        .await?;

    let rendered = app.command("texture list").await?;
    let Responses::Texture(TextureResponse::Textures(TexturesResponse::V1(listed))) =
        rendered.response()
    else {
        panic!("expected Textures, got {:#?}", rendered.response());
    };
    let names: Vec<String> = listed.items.iter().map(|t| t.name.to_string()).collect();

    assert_eq!(names, ["a#b"]);
    Ok(())
}

#[tokio::test]
async fn texture_set_keeps_question_mark_in_name() -> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::new()
        .await?
        .init_host()
        .await?
        .init_project()
        .await?;
    app.command(r#"texture set "a?b" --description "Questioned""#)
        .await?;

    let rendered = app.command("texture list").await?;
    let Responses::Texture(TextureResponse::Textures(TexturesResponse::V1(listed))) =
        rendered.response()
    else {
        panic!("expected Textures, got {:#?}", rendered.response());
    };
    let names: Vec<String> = listed.items.iter().map(|t| t.name.to_string()).collect();

    assert_eq!(names, ["a?b"]);
    Ok(())
}

#[tokio::test]
async fn texture_set_keeps_percent_escape_literal() -> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::new()
        .await?
        .init_host()
        .await?
        .init_project()
        .await?;
    app.command(r#"texture set "a%41b" --description "Escaped""#)
        .await?;

    let rendered = app.command("texture list").await?;
    let Responses::Texture(TextureResponse::Textures(TexturesResponse::V1(listed))) =
        rendered.response()
    else {
        panic!("expected Textures, got {:#?}", rendered.response());
    };
    let names: Vec<String> = listed.items.iter().map(|t| t.name.to_string()).collect();

    assert_eq!(names, ["a%41b"]);
    Ok(())
}

#[tokio::test]
async fn texture_set_accepts_slash_in_name() -> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::new()
        .await?
        .init_host()
        .await?
        .init_project()
        .await?;
    app.command(r#"texture set "a/b" --description "Slashed""#)
        .await?;

    let rendered = app.command("texture list").await?;
    let Responses::Texture(TextureResponse::Textures(TexturesResponse::V1(listed))) =
        rendered.response()
    else {
        panic!("expected Textures, got {:#?}", rendered.response());
    };
    let names: Vec<String> = listed.items.iter().map(|t| t.name.to_string()).collect();

    assert_eq!(names, ["a/b"]);
    Ok(())
}

#[tokio::test]
async fn texture_show_fetches_name_with_reserved_characters()
-> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::new()
        .await?
        .init_host()
        .await?
        .init_project()
        .await?;
    app.commands(&[
        r#"texture set "a" --description "Truncated""#,
        r##"texture set "a#b?c/d%41 e" --description "Reserved""##,
    ])
    .await?;

    let rendered = app.command(r##"texture show "a#b?c/d%41 e""##).await?;
    let Responses::Texture(TextureResponse::TextureDetails(TextureDetailsResponse::V1(details))) =
        rendered.response()
    else {
        panic!("expected TextureDetails, got {:#?}", rendered.response());
    };

    assert_eq!(
        (
            details.texture.name.to_string(),
            details.texture.description.to_string()
        ),
        ("a#b?c/d%41 e".to_string(), "Reserved".to_string())
    );
    Ok(())
}

#[tokio::test]
async fn agent_with_hash_in_name_dreams() -> Result<(), Box<dyn core::error::Error>> {
    let app = TestApp::new()
        .await?
        .init_host()
        .await?
        .init_project()
        .await?
        .seed_core()
        .await?;
    app.command(r##"agent create "a#b" process"##).await?;

    let rendered = app.command(r##"continuity dream "a#b.process""##).await?;
    let Responses::Continuity(ContinuityResponse::Dreaming(DreamingResponse::V1(dreaming))) =
        rendered.response()
    else {
        panic!("expected Dreaming, got {:#?}", rendered.response());
    };

    assert_eq!(dreaming.context.agent.name.to_string(), "a#b.process");
    Ok(())
}
