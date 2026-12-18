//! Test harness — a first-class testing surface for the engine.
//!
//! `TestApp` owns the full lifecycle: config, server, and teardown.
//! Tests interact through the same layers the real host uses:
//! CLI commands go through clap → client → HTTP → service → event log.
//!
//! ```rust,ignore
//! let app = TestApp::new()
//!     .await?
//!     .init_host()
//!     .await?
//!     .init_project()
//!     .await?
//!     .seed_core()
//!     .await?;
//!
//! app.command("agent create thinker process").await?;
//!
//! let client = app.client();
//! let agent = client.agent().get(&GetAgent::V1(...)).await?;
//! ```

use clap::Parser;

use crate::*;

/// A running test application with an isolated data directory and server.
///
/// Every `TestApp` gets its own tempdir and ephemeral-port server.
/// Commands and client calls go through the full HTTP stack.
pub(crate) struct TestApp {
    engine: Engine,
    _dir: tempfile::TempDir,
    _handle: ServerHandle,
}

impl TestApp {
    /// Boot a new test app: tempdir, config, server on a random port.
    /// Uses in-memory databases for speed.
    pub(crate) async fn new() -> Result<Self, Box<dyn core::error::Error>> {
        let dir = tempfile::tempdir().expect("create tempdir");
        Self::with_data_dir_and_mode(dir, DatabaseMode::Memory).await
    }

    /// Boot a test app reusing an externally-staged tempdir. Used by
    /// migration tests that pre-write old-layout files into the data-dir
    /// and need the server to boot against that exact directory (so the
    /// production migration hook runs). Uses file mode (default).
    pub(crate) async fn with_data_dir(
        dir: tempfile::TempDir,
    ) -> Result<Self, Box<dyn core::error::Error>> {
        Self::with_data_dir_and_mode(dir, DatabaseMode::File).await
    }

    /// Boot a test app with an explicit database mode.
    pub(crate) async fn with_data_dir_and_mode(
        dir: tempfile::TempDir,
        mode: DatabaseMode,
    ) -> Result<Self, Box<dyn core::error::Error>> {
        let mut config = Config::builder()
            .data_dir(dir.path().to_path_buf())
            .project(ProjectName::new("test"))
            .output(OutputMode::Json)
            .service(
                ServiceConfig::builder()
                    .address("127.0.0.1:0".parse().unwrap())
                    .build(),
            )
            // Tighter fetch window for tests — patience semantics still
            // exercised, but missing-entity tests don't pay the production
            // 2-second wait per call.
            .fetch(Fetch {
                interval: std::time::Duration::from_millis(2),
                timeout: std::time::Duration::from_millis(100),
            })
            .database(DatabaseConfig::builder().mode(mode).build())
            .build();

        let handle = Server::new(config.clone()).spawn().await?;
        config.service.address = handle.address();

        // Wait for the server to finish booting (HostKey::ensure, DB setup)
        // before any test makes requests. Otherwise Client::from_config
        // races against HostKey creation and falls back to anonymous auth.
        wait_for_server(&config).await?;

        let engine = Engine::new(config);

        Ok(Self {
            engine,
            _dir: dir,
            _handle: handle,
        })
    }

    /// Restart the file-backed server over the same host and project logs.
    pub(crate) async fn restart(self) -> Result<Self, Box<dyn core::error::Error>> {
        let Self { _handle, _dir, .. } = self;
        drop(_handle);
        Self::with_data_dir(_dir).await
    }

    /// Initialize the host database and default tenant/actor.
    pub(crate) async fn init_host(self) -> Result<Self, Box<dyn core::error::Error>> {
        self.command("host init --name test").await?;
        Ok(self)
    }

    /// Create a project with the default name.
    pub(crate) async fn init_project(self) -> Result<Self, Box<dyn core::error::Error>> {
        let project = self.engine.config().project.to_string();
        self.command(&format!("project create --name {project}"))
            .await?;
        Ok(self)
    }

    /// Seed the core vocabulary (textures, levels, sensations, etc.).
    pub(crate) async fn seed_core(self) -> Result<Self, Box<dyn core::error::Error>> {
        self.command("seed core").await?;
        Ok(self)
    }

    /// Execute a CLI command string through the full stack.
    ///
    /// The command is parsed through clap, dispatched through the engine,
    /// and exercised against the running server. This is the same path
    /// the real binary takes.
    ///
    /// ```rust,ignore
    /// app.command("agent create thinker process").await?;
    /// app.command("persona show process").await?;
    /// ```
    pub(crate) async fn command(
        &self,
        input: &str,
    ) -> Result<Rendered<Responses>, Box<dyn core::error::Error>> {
        // Build the arg list: "oneiros" + the user's command tokens.
        // Prepend global flags so clap routes to the right config.
        let config = self.engine.config();
        let mut args: Vec<String> = vec![
            "oneiros".into(),
            "--data-dir".into(),
            config.data_dir.display().to_string(),
            "--project".into(),
            config.project.to_string(),
        ];
        args.extend(
            shlex::split(input)
                .unwrap_or_else(|| panic!("invalid shell words in command: {input}")),
        );

        let cli = Cli::try_parse_from(&args)?;

        // Execute against our engine's config (which has the correct port).
        Ok(self.engine.execute(&cli).await?)
    }

    /// Execute a batch of CLI command strings in order, stopping at the
    /// first failure. Fixtures read best as the commands a user would type.
    ///
    /// ```rust,ignore
    /// app.commands(&[
    ///     r#"agent create gov process --description "Governor agent""#,
    ///     r#"cognition add gov.process observation "Seeds need tending""#,
    /// ])
    /// .await?;
    /// ```
    pub(crate) async fn commands(
        &self,
        inputs: &[&str],
    ) -> Result<Vec<Rendered<Responses>>, Box<dyn core::error::Error>> {
        let mut rendered = Vec::with_capacity(inputs.len());
        for input in inputs {
            rendered.push(self.command(input).await?);
        }
        Ok(rendered)
    }

    /// Get a typed HTTP client connected to this app's server.
    ///
    /// The client authenticates with the project's token (written during
    /// `init_project`). Domain-specific clients are available via methods
    /// like `.persona()`, `.agent()`, etc.
    pub(crate) fn client(&self) -> TestClient {
        let client = Client::from_config(self.engine.config()).expect("test client");
        TestClient { client }
    }

    pub(crate) fn testable<'this>(&'this self) -> Testables<'this> {
        Testables { app: self }
    }

    /// The engine config — useful for tests that need the underlying
    /// ProjectLog alongside the HTTP stack.
    pub(crate) fn config(&self) -> &Config {
        self.engine.config()
    }

    /// The base URL of the running server (e.g. `http://127.0.0.1:PORT`).
    pub(crate) fn base_url(&self) -> String {
        self.engine.config().base_url()
    }

    /// The MCP endpoint URL (e.g. `http://127.0.0.1:PORT/mcp`).
    pub(crate) fn mcp_url(&self) -> String {
        format!("{}/mcp", self.base_url())
    }

    /// The project token, if one exists (written during `init_project`).
    pub(crate) fn token(&self) -> Option<Token> {
        self.engine.config().token()
    }
}

pub(crate) struct Testables<'testable> {
    app: &'testable TestApp,
}

impl<'testable> Testables<'testable> {
    pub(crate) async fn cognitions(
        &self,
        request: ListCognitions,
    ) -> Result<Vec<String>, Box<dyn core::error::Error>> {
        let items = match self.app.client().cognition().list(&request).await? {
            CognitionResponse::Cognitions(CognitionsResponse::V1(listed)) => listed.items,
            CognitionResponse::NoCognitions => Vec::new(),
            other => panic!("expected Cognitions, got {other:#?}"),
        };
        let mut items = items
            .iter()
            .map(|item| item.content.to_string())
            .collect::<Vec<String>>();

        items.sort();

        Ok(items)
    }

    pub(crate) async fn memories(
        &self,
        request: ListMemories,
    ) -> Result<Vec<String>, Box<dyn core::error::Error>> {
        let items = match self.app.client().memory().list(&request).await? {
            MemoryResponse::Memories(MemoriesResponse::V1(listed)) => listed.items,
            MemoryResponse::NoMemories => Vec::new(),
            other => panic!("expected Memories, got {other:#?}"),
        };

        let mut items = items
            .iter()
            .map(|item| item.content.to_string())
            .collect::<Vec<String>>();

        items.sort();

        Ok(items)
    }

    pub(crate) async fn experiences(
        &self,
        request: ListExperiences,
    ) -> Result<Vec<String>, Box<dyn core::error::Error>> {
        let items = match self.app.client().experience().list(&request).await? {
            ExperienceResponse::Experiences(ExperiencesResponse::V1(listed)) => listed.items,
            ExperienceResponse::NoExperiences => Vec::new(),
            other => panic!("expected Experiences, got {other:#?}"),
        };

        let mut items = items
            .iter()
            .map(|item| item.description.to_string())
            .collect::<Vec<String>>();

        items.sort();

        Ok(items)
    }

    pub(crate) async fn agents(
        &self,
        request: ListAgents,
    ) -> Result<Vec<String>, Box<dyn core::error::Error>> {
        let items = match self.app.client().agent().list(&request).await? {
            AgentResponse::Agents(AgentsResponse::V1(listed)) => listed.items,
            AgentResponse::NoAgents => Vec::new(),
            other => panic!("expected Agents, got {other:#?}"),
        };
        let mut items = items
            .iter()
            .map(|item| item.name.to_string())
            .collect::<Vec<String>>();

        items.sort();

        Ok(items)
    }
}

/// A typed HTTP client for test assertions.
///
/// Wraps the shared `Client` and exposes per-domain helpers. Each accessor
/// returns a borrowing wrapper (e.g. `AgentClient<'a>`) that knows how to
/// dispatch typed `ClientRequest`s and decode the response bytes back into
/// the matching response shape.
///
/// Production code dispatches typed requests via `ClientRequest::execute_request`
/// directly — these wrappers exist only for tests, and only carry the methods
/// the suite actually exercises. Add to a wrapper here when a workflow needs
/// a new shape; do not let test ergonomics leak into the production client.
pub(crate) struct TestClient {
    client: Client,
}

impl TestClient {
    pub(crate) fn persona(&self) -> PersonaClient<'_> {
        PersonaClient::new(&self.client)
    }

    pub(crate) fn agent(&self) -> AgentClient<'_> {
        AgentClient::new(&self.client)
    }

    pub(crate) fn level(&self) -> LevelClient<'_> {
        LevelClient::new(&self.client)
    }

    pub(crate) fn texture(&self) -> TextureClient<'_> {
        TextureClient::new(&self.client)
    }

    pub(crate) fn sensation(&self) -> SensationClient<'_> {
        SensationClient::new(&self.client)
    }

    pub(crate) fn nature(&self) -> NatureClient<'_> {
        NatureClient::new(&self.client)
    }

    pub(crate) fn urge(&self) -> UrgeClient<'_> {
        UrgeClient::new(&self.client)
    }

    pub(crate) fn cognition(&self) -> CognitionClient<'_> {
        CognitionClient::new(&self.client)
    }

    pub(crate) fn memory(&self) -> MemoryClient<'_> {
        MemoryClient::new(&self.client)
    }

    pub(crate) fn experience(&self) -> ExperienceClient<'_> {
        ExperienceClient::new(&self.client)
    }

    pub(crate) fn connection(&self) -> ConnectionClient<'_> {
        ConnectionClient::new(&self.client)
    }

    pub(crate) fn storage(&self) -> StorageClient<'_> {
        StorageClient::new(&self.client)
    }

    pub(crate) fn continuity(&self) -> ContinuityClient<'_> {
        ContinuityClient::new(&self.client)
    }

    pub(crate) fn search(&self) -> SearchClient<'_> {
        SearchClient::new(&self.client)
    }

    pub(crate) fn trail(&self) -> TrailClient<'_> {
        TrailClient::new(&self.client)
    }

    pub(crate) fn pressure(&self) -> PressureClient<'_> {
        PressureClient::new(&self.client)
    }

    pub(crate) fn tenant(&self) -> TenantClient<'_> {
        TenantClient::new(&self.client)
    }

    pub(crate) fn actor(&self) -> ActorClient<'_> {
        ActorClient::new(&self.client)
    }

    pub(crate) fn project(&self) -> ProjectClient<'_> {
        ProjectClient::new(&self.client)
    }

    pub(crate) fn ticket(&self) -> TicketClient<'_> {
        TicketClient::new(&self.client)
    }

    pub(crate) fn bookmark(&self) -> BookmarkClient<'_> {
        BookmarkClient::new(&self.client)
    }
}

/// Decode bytes from the shared client into a typed response. The shared
/// `Client` returns raw bytes; each test wrapper turns those into the
/// domain's response enum and surfaces serde failures as
/// `ClientError::InvalidRequest` (the only string-bearing variant we have).
fn decode<R: serde::de::DeserializeOwned>(bytes: Vec<u8>, domain: &str) -> Result<R, ClientError> {
    serde_json::from_slice(&bytes)
        .map_err(|error| ClientError::InvalidRequest(format!("{domain} response: {error}")))
}

// ---------------------------------------------------------------------------
// Per-domain test wrappers.
//
// One borrowing wrapper per domain. Methods are added when a test reaches for
// them; production CLI/MCP/HTTP layers dispatch `ClientRequest::execute_request`
// directly without going through these.
// ---------------------------------------------------------------------------

pub(crate) struct AgentClient<'a> {
    client: &'a Client,
}

impl<'a> AgentClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn create(&self, request: &CreateAgent) -> Result<AgentResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "agent")
    }

    pub(crate) async fn get(&self, request: &GetAgent) -> Result<AgentResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "agent")
    }

    pub(crate) async fn list(&self, request: &ListAgents) -> Result<AgentResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "agent")
    }
}

pub(crate) struct CognitionClient<'a> {
    client: &'a Client,
}

impl<'a> CognitionClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn add(
        &self,
        request: &AddCognition,
    ) -> Result<CognitionResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "cognition")
    }

    pub(crate) async fn list(
        &self,
        request: &ListCognitions,
    ) -> Result<CognitionResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "cognition")
    }
}

pub(crate) struct ContinuityClient<'a> {
    client: &'a Client,
}

impl<'a> ContinuityClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn emerge(
        &self,
        request: &EmergeAgent,
    ) -> Result<ContinuityResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "continuity")
    }

    pub(crate) async fn dream(&self, agent: &AgentName) -> Result<ContinuityResponse, ClientError> {
        self.dream_with(agent, &DreamOverrides::default()).await
    }

    pub(crate) async fn dream_with(
        &self,
        agent: &AgentName,
        overrides: &DreamOverrides,
    ) -> Result<ContinuityResponse, ClientError> {
        // `DreamAgent` doesn't carry overrides — the handler reads them
        // from the query string — so tests that want explicit overrides
        // append them to the request's own path and call the raw client.
        let request: DreamAgent = DreamAgent::builder_v1().agent(agent.clone()).build().into();
        let call = RouteCall::of(&request)?;
        let overrides = serde_urlencoded::to_string(overrides)
            .map_err(|error| ClientError::InvalidRequest(error.to_string()))?;
        let path = match overrides.as_str() {
            "" => call.path().to_string(),
            overrides => format!("{}?{overrides}", call.path()),
        };
        let bytes = self.client.post(&path, &serde_json::Value::Null).await?;
        decode(bytes, "continuity")
    }

    pub(crate) async fn introspect(
        &self,
        agent: &AgentName,
    ) -> Result<ContinuityResponse, ClientError> {
        let request: IntrospectAgent = IntrospectAgent::builder_v1()
            .agent(agent.clone())
            .build()
            .into();
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "continuity")
    }

    pub(crate) async fn reflect(
        &self,
        agent: &AgentName,
    ) -> Result<ContinuityResponse, ClientError> {
        let request: ReflectAgent = ReflectAgent::builder_v1()
            .agent(agent.clone())
            .build()
            .into();
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "continuity")
    }

    pub(crate) async fn sleep(&self, agent: &AgentName) -> Result<ContinuityResponse, ClientError> {
        let request: SleepAgent = SleepAgent::builder_v1().agent(agent.clone()).build().into();
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "continuity")
    }

    pub(crate) async fn recede(
        &self,
        agent: &AgentName,
    ) -> Result<ContinuityResponse, ClientError> {
        let request: RecedeAgent = RecedeAgent::builder_v1()
            .agent(agent.clone())
            .build()
            .into();
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "continuity")
    }

    pub(crate) async fn guidebook(
        &self,
        agent: &AgentName,
    ) -> Result<ContinuityResponse, ClientError> {
        let request: GuidebookAgent = GuidebookAgent::builder_v1()
            .agent(agent.clone())
            .build()
            .into();
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "continuity")
    }

    pub(crate) async fn status(&self) -> Result<ContinuityResponse, ClientError> {
        let request: StatusAgent = StatusAgent::builder_v1().build().into();
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "continuity")
    }
}

pub(crate) struct StorageClient<'a> {
    client: &'a Client,
}

impl<'a> StorageClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn upload(
        &self,
        request: &UploadStorage,
    ) -> Result<StorageResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "storage")
    }

    pub(crate) async fn show(&self, request: &GetStorage) -> Result<StorageResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "storage")
    }

    pub(crate) async fn list(&self, request: &ListStorage) -> Result<StorageResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "storage")
    }

    pub(crate) async fn remove(
        &self,
        request: &RemoveStorage,
    ) -> Result<StorageResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "storage")
    }
}

pub(crate) struct MemoryClient<'a> {
    client: &'a Client,
}

impl<'a> MemoryClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn add(&self, request: &AddMemory) -> Result<MemoryResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "memory")
    }

    pub(crate) async fn list(&self, request: &ListMemories) -> Result<MemoryResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "memory")
    }

    pub(crate) async fn get(&self, request: &GetMemory) -> Result<MemoryResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "memory")
    }
}

pub(crate) struct ExperienceClient<'a> {
    client: &'a Client,
}

impl<'a> ExperienceClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn create(
        &self,
        request: &CreateExperience,
    ) -> Result<ExperienceResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "experience")
    }

    pub(crate) async fn list(
        &self,
        request: &ListExperiences,
    ) -> Result<ExperienceResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "experience")
    }

    pub(crate) async fn get(
        &self,
        request: &GetExperience,
    ) -> Result<ExperienceResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "experience")
    }
}

pub(crate) struct ConnectionClient<'a> {
    client: &'a Client,
}

impl<'a> ConnectionClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn create(
        &self,
        request: &CreateConnection,
    ) -> Result<ConnectionResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "connection")
    }

    pub(crate) async fn list(
        &self,
        request: &ListConnections,
    ) -> Result<ConnectionResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "connection")
    }

    pub(crate) async fn get(
        &self,
        request: &GetConnection,
    ) -> Result<ConnectionResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "connection")
    }

    pub(crate) async fn remove(
        &self,
        request: &RemoveConnection,
    ) -> Result<ConnectionResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "connection")
    }
}

pub(crate) struct PressureClient<'a> {
    client: &'a Client,
}

impl<'a> PressureClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn get(&self, request: &GetPressure) -> Result<PressureResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "pressure")
    }
}

pub(crate) struct PersonaClient<'a> {
    client: &'a Client,
}

impl<'a> PersonaClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn set(&self, request: &SetPersona) -> Result<PersonaResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "persona")
    }

    pub(crate) async fn get(&self, request: &GetPersona) -> Result<PersonaResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "persona")
    }

    pub(crate) async fn list(
        &self,
        request: &ListPersonas,
    ) -> Result<PersonaResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "persona")
    }
}

pub(crate) struct LevelClient<'a> {
    client: &'a Client,
}

impl<'a> LevelClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn set(&self, request: &SetLevel) -> Result<LevelResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "level")
    }

    pub(crate) async fn get(&self, request: &GetLevel) -> Result<LevelResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "level")
    }

    pub(crate) async fn list(&self, request: &ListLevels) -> Result<LevelResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "level")
    }
}

pub(crate) struct TextureClient<'a> {
    client: &'a Client,
}

impl<'a> TextureClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn get(&self, request: &GetTexture) -> Result<TextureResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "texture")
    }
}

pub(crate) struct SensationClient<'a> {
    client: &'a Client,
}

impl<'a> SensationClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn get(
        &self,
        request: &GetSensation,
    ) -> Result<SensationResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "sensation")
    }
}

pub(crate) struct NatureClient<'a> {
    client: &'a Client,
}

impl<'a> NatureClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn get(&self, request: &GetNature) -> Result<NatureResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "nature")
    }
}

pub(crate) struct UrgeClient<'a> {
    client: &'a Client,
}

impl<'a> UrgeClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn get(&self, request: &GetUrge) -> Result<UrgeResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "urge")
    }
}

pub(crate) struct SearchClient<'a> {
    client: &'a Client,
}

impl<'a> SearchClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn search(
        &self,
        request: &SearchQuery,
    ) -> Result<SearchResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "search")
    }
}

pub(crate) struct TrailClient<'a> {
    client: &'a Client,
}

impl<'a> TrailClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn of(&self, request: &TrailOf) -> Result<TrailResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "trail")
    }

    pub(crate) async fn from(&self, request: &TrailFrom) -> Result<TrailResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "trail")
    }
}

pub(crate) struct TenantClient<'a> {
    client: &'a Client,
}

impl<'a> TenantClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn create(
        &self,
        request: &CreateTenant,
    ) -> Result<TenantResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "tenant")
    }

    pub(crate) async fn list(&self, request: &ListTenants) -> Result<TenantResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "tenant")
    }
}

pub(crate) struct ActorClient<'a> {
    client: &'a Client,
}

impl<'a> ActorClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn create(&self, request: &CreateActor) -> Result<ActorResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "actor")
    }

    pub(crate) async fn get(&self, request: &GetActor) -> Result<ActorResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "actor")
    }

    pub(crate) async fn list(&self, request: &ListActors) -> Result<ActorResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "actor")
    }
}

pub(crate) struct ProjectClient<'a> {
    client: &'a Client,
}

impl<'a> ProjectClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn create(
        &self,
        request: &CreateProject,
    ) -> Result<ProjectResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "project")
    }

    pub(crate) async fn get(&self, request: &GetProject) -> Result<ProjectResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "project")
    }

    pub(crate) async fn list(
        &self,
        request: &ListProjects,
    ) -> Result<ProjectResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "project")
    }
}

pub(crate) struct TicketClient<'a> {
    client: &'a Client,
}

impl<'a> TicketClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn issue(
        &self,
        request: &CreateTicket,
    ) -> Result<TicketResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "ticket")
    }

    pub(crate) async fn get(&self, request: &GetTicket) -> Result<TicketResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "ticket")
    }

    pub(crate) async fn list(&self, request: &ListTickets) -> Result<TicketResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "ticket")
    }

    pub(crate) async fn validate(
        &self,
        request: &ValidateTicket,
    ) -> Result<TicketResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "ticket")
    }
}

pub(crate) struct BookmarkClient<'a> {
    client: &'a Client,
}

impl<'a> BookmarkClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn list(
        &self,
        request: &ListBookmarks,
    ) -> Result<BookmarkResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "bookmark")
    }
}

pub(crate) struct HostClient<'a> {
    client: &'a Client,
}

impl<'a> HostClient<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub(crate) async fn init(&self, request: &InitHost) -> Result<HostResponse, ClientError> {
        let bytes = request.execute_request(self.client).await?;
        decode(bytes, "host")
    }
}

// ---------------------------------------------------------------------------
// Route probe.
// ---------------------------------------------------------------------------

/// A server that answers every resource route with what it received,
/// instead of running the handler.
///
/// It mounts the real resource router (`Server::resource_router`) with an
/// echoing route layer, so a request only reaches the echo when the router
/// would have dispatched it there. `agree` sends a request through its
/// real `ClientRequest` impl and reports the route it reached next to the
/// route it declares, and the request the server would decode next to the
/// one that was sent.
pub(crate) struct RouteProbe {
    client: Client,
    routes: std::sync::Arc<ProbeRoutes>,
    _dir: tempfile::TempDir,
    _server: tokio::task::JoinHandle<()>,
}

/// The probe's view of the router, as `(method, template)` pairs.
#[derive(Default)]
struct ProbeRoutes {
    /// Every documented resource route — known once the API is finished.
    served: std::sync::OnceLock<std::collections::BTreeSet<(String, String)>>,
    visited: std::sync::Mutex<std::collections::BTreeSet<(String, String)>>,
}

/// What one request looked like from both ends of the wire. Nulls are
/// dropped from `sent` and `received`, so a request that the server
/// upcasts to a newer version still compares equal.
#[derive(Debug)]
pub(crate) struct RouteAgreement {
    pub(crate) request: &'static str,
    /// `(method, documented path)` from the request's `ResourceRoute`.
    pub(crate) declared: (String, String),
    /// `(method, matched path)` the router dispatched to, or the client
    /// error when it dispatched nowhere.
    pub(crate) served: (String, String),
    pub(crate) sent: serde_json::Value,
    /// The request rebuilt from the path, query, and body the server saw,
    /// the way the handlers extract it: path parameters (under the fields
    /// their template binds them to) plus the query for
    /// GET and DELETE, the body with path parameters laid over it for POST
    /// and PUT.
    pub(crate) received: serde_json::Value,
}

/// The parts of a request the echo layer saw.
#[derive(serde::Serialize, serde::Deserialize)]
struct ProbeEcho {
    method: String,
    matched: String,
    params: Vec<(String, String)>,
    query: Option<String>,
    body: Option<serde_json::Value>,
}

impl RouteProbe {
    pub(crate) async fn new() -> Result<Self, Box<dyn core::error::Error>> {
        let dir = tempfile::tempdir()?;
        let config = Config::builder()
            .data_dir(dir.path().to_path_buf())
            .database(DatabaseConfig::builder().mode(DatabaseMode::Memory).build())
            .build();
        let state = ServerState::bind(config).await?;

        let routes = std::sync::Arc::new(ProbeRoutes::default());
        let mut api = aide::openapi::OpenApi::default();
        let router = Server::resource_router()
            .route_layer(axum::middleware::from_fn_with_state(
                routes.clone(),
                probe_echo,
            ))
            .finish_api(&mut api)
            .with_state(state);

        let served = api
            .paths
            .iter()
            .flat_map(|paths| paths.iter())
            .filter_map(|(path, item)| item.as_item().map(|item| (path, item)))
            .flat_map(|(path, item)| {
                item.iter()
                    .map(move |(method, _)| (method.to_uppercase(), path.clone()))
            })
            .collect();
        routes.served.set(served).ok();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.ok();
        });

        Ok(Self {
            client: Client::new(format!("http://{address}")),
            routes,
            _dir: dir,
            _server: server,
        })
    }

    /// Send `request` through its client and compare both ends.
    pub(crate) async fn agree<R>(&self, request: R) -> RouteAgreement
    where
        R: ClientRequest<Error = ClientError>
            + ResourceRoute
            + serde::Serialize
            + serde::de::DeserializeOwned,
    {
        let name = core::any::type_name::<R>();
        let request_name = name.rsplit("::").next().unwrap_or(name);
        let template = R::template();
        let declared = (R::method().as_str().to_string(), template.path());
        let sent = without_nulls(serde_json::to_value(&request).expect("request serializes"));

        let echo = match request.execute_request(&self.client).await {
            Ok(bytes) => serde_json::from_slice::<ProbeEcho>(&bytes).expect("probe echo"),
            Err(error) => {
                return RouteAgreement {
                    request: request_name,
                    declared,
                    served: (error.to_string(), String::new()),
                    sent,
                    received: serde_json::Value::Null,
                };
            }
        };

        // Path parameters arrive under their documented names; the
        // template says which request field each one fills.
        let params: Vec<(String, String)> = echo
            .params
            .into_iter()
            .map(|(name, value)| {
                let field = template
                    .params()
                    .into_iter()
                    .find(|param| param.name == name)
                    .map_or(name.clone(), |param| param.field.to_string());
                (field, value)
            })
            .collect();

        let decoded = match echo.method.as_str() {
            "GET" | "DELETE" => {
                let mut form = form_urlencoded::Serializer::new(String::new());
                form.extend_pairs(&params);
                if let Some(query) = &echo.query {
                    form.extend_pairs(form_urlencoded::parse(query.as_bytes()));
                }
                serde_urlencoded::from_str::<R>(&form.finish()).map_err(|error| error.to_string())
            }
            _ => {
                let mut body = match echo.body {
                    Some(serde_json::Value::Object(body)) => body,
                    _ => serde_json::Map::new(),
                };
                for (key, value) in params {
                    body.insert(key, serde_json::Value::String(value));
                }
                serde_json::from_value::<R>(serde_json::Value::Object(body))
                    .map_err(|error| error.to_string())
            }
        };
        let received = match decoded {
            Ok(decoded) => {
                without_nulls(serde_json::to_value(&decoded).expect("request serializes"))
            }
            Err(error) => serde_json::Value::String(format!("undecodable: {error}")),
        };

        RouteAgreement {
            request: request_name,
            declared,
            served: (echo.method, echo.matched),
            sent,
            received,
        }
    }

    /// Documented resource routes no `agree` call has reached, as
    /// `(method, template)`.
    pub(crate) fn unvisited(&self) -> Vec<(String, String)> {
        let visited = self.routes.visited.lock().expect("probe visits");
        let served = self.routes.served.get().expect("probe routes");
        served.difference(&visited).cloned().collect()
    }
}

/// The probe's route layer: records the visit and echoes the request,
/// never calling the handler.
///
/// A route layer wraps the whole method router, method-not-allowed
/// fallback included, so the layer itself refuses methods the route
/// doesn't serve.
async fn probe_echo(
    axum::extract::State(routes): axum::extract::State<std::sync::Arc<ProbeRoutes>>,
    matched: axum::extract::MatchedPath,
    params: axum::extract::RawPathParams,
    request: axum::extract::Request,
    _next: axum::middleware::Next,
) -> Result<axum::Json<ProbeEcho>, axum::http::StatusCode> {
    let method = request.method().to_string();
    let matched = matched.as_str().to_string();
    let route = (method.clone(), matched.clone());
    if !routes
        .served
        .get()
        .is_some_and(|served| served.contains(&route))
    {
        return Err(axum::http::StatusCode::METHOD_NOT_ALLOWED);
    }
    let params = params
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    let query = request.uri().query().map(str::to_string);
    let body = axum::body::to_bytes(request.into_body(), usize::MAX)
        .await
        .expect("probe body");
    let body = (!body.is_empty()).then(|| serde_json::from_slice(&body).expect("JSON body"));

    routes.visited.lock().expect("probe visits").insert(route);

    Ok(axum::Json(ProbeEcho {
        method,
        matched,
        params,
        query,
        body,
    }))
}

fn without_nulls(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => map
            .into_iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(key, value)| (key, without_nulls(value)))
            .collect(),
        serde_json::Value::Array(items) => items.into_iter().map(without_nulls).collect(),
        other => other,
    }
}

/// Poll the server's `/health` endpoint until it responds, then wait
/// one extra tick so that `HostKey::ensure()` has completed inside
/// the spawned server task. Without this, tests that create clients
/// with `Client::from_config` race against host key generation and
/// fall back to anonymous auth — which the new middleware rejects.
async fn wait_for_server(config: &Config) -> Result<(), Box<dyn core::error::Error>> {
    let health_url = format!("{}/health", config.base_url());
    let client = reqwest::Client::new();
    for _ in 0..100 {
        if client.get(&health_url).send().await.is_ok() {
            // Server is responding — but HostKey::ensure() may not have
            // written the key file to disk yet (it runs inside the spawned
            // task just before the listener starts accepting). Give the
            // filesystem one more tick.
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    Err("server did not become healthy within timeout".into())
}
