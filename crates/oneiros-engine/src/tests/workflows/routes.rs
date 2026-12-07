//! Route agreement — every client request reaches the route its type
//! declares, carrying the request the server will decode.
//!
//! Each request below goes through its real `ClientRequest` impl to a
//! probe mounted on the real resource router. The probe answers with the
//! route it was dispatched to and the path, query, and body it saw, so a
//! client that drifts from its route — a wrong path, a dropped field, a
//! value that loses characters on the way — shows up as a mismatch.
//!
//! Names are deliberately awkward (`a b#c?d/e%41+f é`): unencoded, `#`
//! and `?` truncate a path segment, `/` adds one, and `%41` decodes to
//! `A`. Filters are off their defaults, so a dropped `limit` or `offset`
//! is visible too.

use serde_json::{from_value, json};

use crate::tests::harness::RouteProbe;
use crate::*;

#[tokio::test]
async fn every_request_agrees_with_its_route() -> Result<(), Box<dyn core::error::Error>> {
    let probe = RouteProbe::new().await?;
    let name = "a b#c?d/e%41+f é";
    let lens = "texture(observation) & agent(gov.process)";
    let filters = json!({ "limit": 7, "offset": 3 });
    let cognition_ref = RefToken::new(Ref::cognition(CognitionId::new()));
    let agent_ref = RefToken::new(Ref::agent(AgentId::new()));

    let agreements = vec![
        // actor
        probe
            .agree::<CreateActor>(from_value(
                json!({ "tenant_id": TenantId::new(), "name": name }),
            )?)
            .await,
        probe
            .agree::<GetActor>(from_value(json!({ "key": ActorId::new() }))?)
            .await,
        probe
            .agree::<ListActors>(from_value(filters.clone())?)
            .await,
        // agent
        probe
            .agree::<CreateAgent>(from_value(json!({
                "name": name,
                "persona": name,
                "description": "Governor agent",
                "prompt": "Tend the garden",
            }))?)
            .await,
        probe
            .agree::<GetAgent>(from_value(json!({ "key": name }))?)
            .await,
        probe
            .agree::<ListAgents>(from_value(
                json!({ "query": "#317 a+b", "lens": lens, "limit": 7, "offset": 3 }),
            )?)
            .await,
        probe
            .agree::<UpdateAgent>(from_value(json!({
                "name": name,
                "persona": name,
                "description": "Governor agent",
                "prompt": "Tend the garden",
            }))?)
            .await,
        probe
            .agree::<RemoveAgent>(from_value(json!({ "name": name }))?)
            .await,
        // bookmark
        probe
            .agree::<CreateBookmark>(from_value(json!({
                "name": name,
                "event_ids": [EventId::new()],
                "from_slice": name,
            }))?)
            .await,
        probe
            .agree::<SwitchBookmark>(from_value(json!({ "name": name }))?)
            .await,
        probe
            .agree::<MergeBookmark>(from_value(json!({ "source": name }))?)
            .await,
        probe
            .agree::<ListBookmarks>(ListBookmarks::V2(from_value(
                json!({ "limit": 7, "offset": 3, "from": name }),
            )?))
            .await,
        probe
            .agree::<ListBookmarks>(ListBookmarks::V1(from_value(filters.clone())?))
            .await,
        probe
            .agree::<ShareBookmark>(from_value(
                json!({ "name": name, "actor_id": ActorId::new() }),
            )?)
            .await,
        probe
            .agree::<FollowBookmark>(from_value(
                json!({ "uri": "oneiros://peer/bookmark?x=1#y", "name": name }),
            )?)
            .await,
        probe
            .agree::<CollectBookmark>(CollectBookmark::V2(from_value(
                json!({ "name": name, "from": name, "as_name": name }),
            )?))
            .await,
        probe
            .agree::<CollectBookmark>(CollectBookmark::V1(from_value(json!({ "name": name }))?))
            .await,
        probe
            .agree::<UnfollowBookmark>(from_value(json!({ "name": name }))?)
            .await,
        probe
            .agree::<SubmitBookmark>(SubmitBookmark::V2(from_value(
                json!({ "peer": name, "name": name, "as_name": name }),
            )?))
            .await,
        probe
            .agree::<SubmitBookmark>(SubmitBookmark::V1(from_value(
                json!({ "peer": name, "name": name }),
            )?))
            .await,
        // cognition
        probe
            .agree::<AddCognition>(from_value(
                json!({ "agent": name, "texture": name, "content": "Tracking #317" }),
            )?)
            .await,
        probe
            .agree::<GetCognition>(from_value(json!({ "key": CognitionId::new() }))?)
            .await,
        probe
            .agree::<GetCognition>(from_value(json!({ "key": cognition_ref }))?)
            .await,
        probe
            .agree::<ListCognitions>(from_value(json!({
                "agent": name,
                "texture": name,
                "query": "#317 a+b",
                "lens": lens,
                "limit": 7,
                "offset": 3,
            }))?)
            .await,
        // connection
        probe
            .agree::<CreateConnection>(from_value(json!({
                "nature": name,
                "from_ref": cognition_ref,
                "to_ref": agent_ref,
            }))?)
            .await,
        probe
            .agree::<GetConnection>(from_value(json!({ "key": ConnectionId::new() }))?)
            .await,
        probe
            .agree::<ListConnections>(from_value(
                json!({ "entity": agent_ref, "lens": lens, "limit": 7, "offset": 3 }),
            )?)
            .await,
        probe
            .agree::<RemoveConnection>(from_value(json!({ "key": ConnectionId::new() }))?)
            .await,
        // continuity
        probe
            .agree::<EmergeAgent>(from_value(
                json!({ "name": name, "persona": name, "description": "Governor agent" }),
            )?)
            .await,
        probe
            .agree::<StatusAgent>(from_value(filters.clone())?)
            .await,
        probe
            .agree::<RecedeAgent>(from_value(json!({ "agent": name }))?)
            .await,
        probe
            .agree::<WakeAgent>(from_value(json!({ "agent": name }))?)
            .await,
        probe
            .agree::<DreamAgent>(from_value(json!({ "agent": name }))?)
            .await,
        probe
            .agree::<IntrospectAgent>(from_value(json!({ "agent": name }))?)
            .await,
        probe
            .agree::<ReflectAgent>(from_value(json!({ "agent": name }))?)
            .await,
        probe
            .agree::<SenseContent>(from_value(
                json!({ "agent": name, "content": "Something arrived" }),
            )?)
            .await,
        probe
            .agree::<SleepAgent>(from_value(json!({ "agent": name }))?)
            .await,
        probe
            .agree::<GuidebookAgent>(from_value(json!({ "agent": name }))?)
            .await,
        // experience
        probe
            .agree::<CreateExperience>(from_value(
                json!({ "agent": name, "sensation": name, "description": "A thread" }),
            )?)
            .await,
        probe
            .agree::<GetExperience>(from_value(json!({ "key": ExperienceId::new() }))?)
            .await,
        probe
            .agree::<ListExperiences>(from_value(json!({
                "agent": name,
                "sensation": name,
                "query": "#317 a+b",
                "lens": lens,
                "limit": 7,
                "offset": 3,
            }))?)
            .await,
        probe
            .agree::<UpdateExperienceDescription>(from_value(
                json!({ "id": ExperienceId::new(), "description": "A finer thread" }),
            )?)
            .await,
        probe
            .agree::<UpdateExperienceSensation>(from_value(
                json!({ "id": ExperienceId::new(), "sensation": name }),
            )?)
            .await,
        // follow
        probe
            .agree::<GetFollow>(from_value(json!({ "key": FollowId::new() }))?)
            .await,
        probe
            .agree::<ListFollows>(from_value(filters.clone())?)
            .await,
        // host
        probe
            .agree::<InitHost>(from_value(json!({ "name": name, "yes": true }))?)
            .await,
        // lens
        probe
            .agree::<ParseLens>(from_value(json!({ "source": lens }))?)
            .await,
        probe
            .agree::<ExplainLens>(from_value(json!({ "source": lens }))?)
            .await,
        probe
            .agree::<QueryLens>(from_value(json!({ "source": lens }))?)
            .await,
        // level
        probe
            .agree::<SetLevel>(from_value(
                json!({ "name": name, "description": "Kept a while", "prompt": "Keep" }),
            )?)
            .await,
        probe
            .agree::<GetLevel>(from_value(json!({ "key": name }))?)
            .await,
        probe
            .agree::<ListLevels>(from_value(filters.clone())?)
            .await,
        probe
            .agree::<RemoveLevel>(from_value(json!({ "name": name }))?)
            .await,
        // memory
        probe
            .agree::<AddMemory>(from_value(
                json!({ "agent": name, "level": name, "content": "Tracking #317" }),
            )?)
            .await,
        probe
            .agree::<GetMemory>(from_value(json!({ "key": MemoryId::new() }))?)
            .await,
        probe
            .agree::<ListMemories>(from_value(json!({
                "agent": name,
                "level": name,
                "query": "#317 a+b",
                "lens": lens,
                "limit": 7,
                "offset": 3,
            }))?)
            .await,
        // nature
        probe
            .agree::<SetNature>(from_value(
                json!({ "name": name, "description": "Relates", "prompt": "Relate" }),
            )?)
            .await,
        probe
            .agree::<GetNature>(from_value(json!({ "key": name }))?)
            .await,
        probe
            .agree::<ListNatures>(from_value(filters.clone())?)
            .await,
        probe
            .agree::<RemoveNature>(from_value(json!({ "name": name }))?)
            .await,
        // peer
        probe
            .agree::<AddPeer>(from_value(json!({ "address": "peer#1", "name": name }))?)
            .await,
        probe
            .agree::<GetPeer>(from_value(json!({ "key": PeerId::new() }))?)
            .await,
        probe
            .agree::<RemovePeer>(from_value(json!({ "key": PeerId::new() }))?)
            .await,
        probe.agree::<ListPeers>(from_value(filters.clone())?).await,
        // persona
        probe
            .agree::<SetPersona>(from_value(
                json!({ "name": name, "description": "A kind", "prompt": "Be" }),
            )?)
            .await,
        probe
            .agree::<GetPersona>(from_value(json!({ "key": name }))?)
            .await,
        probe
            .agree::<RemovePersona>(from_value(json!({ "name": name }))?)
            .await,
        probe
            .agree::<ListPersonas>(from_value(filters.clone())?)
            .await,
        // pressure
        probe
            .agree::<GetPressure>(from_value(json!({ "agent": name }))?)
            .await,
        probe.agree::<ListPressures>(from_value(json!({}))?).await,
        // project
        probe
            .agree::<CreateProject>(from_value(json!({ "name": name, "yes": true }))?)
            .await,
        probe
            .agree::<GetProject>(from_value(json!({ "key": name }))?)
            .await,
        probe
            .agree::<ListProjects>(from_value(filters.clone())?)
            .await,
        probe
            .agree::<ShareProject>(from_value(json!({ "project": name }))?)
            .await,
        probe
            .agree::<FollowProject>(from_value(
                json!({ "uri": "oneiros://peer/project?x=1#y", "name": name }),
            )?)
            .await,
        // search
        probe
            .agree::<SearchQuery>(from_value(json!({
                "query": "#317 a+b",
                "agent": name,
                "kind": "cognition",
                "texture": name,
                "level": name,
                "sensation": name,
                "limit": 7,
                "offset": 3,
            }))?)
            .await,
        // seed
        probe.agree::<SeedCore>(from_value(json!({}))?).await,
        probe.agree::<SeedAgents>(from_value(json!({}))?).await,
        // sensation
        probe
            .agree::<SetSensation>(from_value(
                json!({ "name": name, "description": "Echoes", "prompt": "Echo" }),
            )?)
            .await,
        probe
            .agree::<GetSensation>(from_value(json!({ "key": name }))?)
            .await,
        probe
            .agree::<RemoveSensation>(from_value(json!({ "name": name }))?)
            .await,
        probe
            .agree::<ListSensations>(from_value(filters.clone())?)
            .await,
        // slice
        probe
            .agree::<CreateSlice>(from_value(json!({ "name": name, "lens_expr": lens }))?)
            .await,
        probe.agree::<ListSlices>(from_value(json!({}))?).await,
        probe
            .agree::<DeleteSlice>(from_value(json!({ "name": name }))?)
            .await,
        probe
            .agree::<DiffSlice>(from_value(json!({ "source": name, "target": name }))?)
            .await,
        // storage
        probe
            .agree::<UploadStorage>(from_value(
                json!({ "key": name, "description": "Notes", "data": [0, 35, 255] }),
            )?)
            .await,
        probe
            .agree::<GetStorage>(from_value(json!({ "key": name }))?)
            .await,
        probe
            .agree::<ListStorage>(from_value(filters.clone())?)
            .await,
        probe
            .agree::<RemoveStorage>(from_value(json!({ "key": name }))?)
            .await,
        // tenant
        probe
            .agree::<CreateTenant>(from_value(json!({ "name": name }))?)
            .await,
        probe
            .agree::<GetTenant>(from_value(json!({ "key": TenantId::new() }))?)
            .await,
        probe
            .agree::<ListTenants>(from_value(filters.clone())?)
            .await,
        // texture
        probe
            .agree::<SetTexture>(from_value(
                json!({ "name": name, "description": "Noticed", "prompt": "Notice" }),
            )?)
            .await,
        probe
            .agree::<GetTexture>(from_value(json!({ "key": name }))?)
            .await,
        probe
            .agree::<RemoveTexture>(from_value(json!({ "name": name }))?)
            .await,
        probe
            .agree::<ListTextures>(from_value(filters.clone())?)
            .await,
        // ticket
        probe
            .agree::<CreateTicket>(from_value(json!({
                "actor_id": ActorId::new(),
                "project_name": name,
                "permissions": ["bookmark-submit"],
            }))?)
            .await,
        probe
            .agree::<GetTicket>(from_value(json!({ "key": TicketId::new() }))?)
            .await,
        probe
            .agree::<ValidateTicket>(from_value(json!({ "token": "a.b#c" }))?)
            .await,
        probe
            .agree::<ListTickets>(from_value(filters.clone())?)
            .await,
        // trail
        probe
            .agree::<TrailOf>(from_value(json!({ "ref": cognition_ref }))?)
            .await,
        probe
            .agree::<TrailFrom>(from_value(json!({ "event": EventId::new() }))?)
            .await,
        // urge
        probe
            .agree::<SetUrge>(from_value(
                json!({ "name": name, "description": "A drive", "prompt": "Drive" }),
            )?)
            .await,
        probe
            .agree::<GetUrge>(from_value(json!({ "key": name }))?)
            .await,
        probe
            .agree::<RemoveUrge>(from_value(json!({ "name": name }))?)
            .await,
        probe.agree::<ListUrges>(from_value(filters.clone())?).await,
    ];

    let drifted: Vec<_> = agreements
        .iter()
        .filter(|agreement| {
            agreement.served != agreement.declared || agreement.received != agreement.sent
        })
        .collect();
    let drifted_requests: Vec<&str> = drifted.iter().map(|agreement| agreement.request).collect();
    // Storage fills `{ref_key=key}` with `StorageRef::encode(key)`, which
    // the handlers decode themselves, so the key can't round-trip as the
    // request's own field. Its routes still have to match.
    assert_eq!(
        drifted_requests,
        ["GetStorage", "RemoveStorage"],
        "drifted: {drifted:#?}"
    );
    assert!(
        drifted
            .iter()
            .all(|agreement| agreement.served == agreement.declared),
        "misrouted: {drifted:#?}"
    );

    assert_eq!(probe.unvisited(), Vec::<(String, String)>::new());
    Ok(())
}
