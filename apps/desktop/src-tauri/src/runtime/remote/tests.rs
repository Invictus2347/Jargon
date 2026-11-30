use super::*;
use crate::local_cli::{CliError, Exec, Output, Provider, Spec};
use jargon_compose::{
    builtin_role_brief, CapabilityMode, ContextScope, Controls, CustomRole, EffectiveStyle, Format,
    Identity, Intent, IntentSource, Length, Level, Mode, Perspective, PolicyStamp, Request,
    RuleRef, RuleSource, Tone, POLICY, POLICY_VERSION,
};
use std::sync::Mutex;

fn service(route: u8, provider: Provider) -> CliService {
    CliService {
        provider,
        route: Arc::new(AtomicU8::new(route)),
        failure: Default::default(),
    }
}

#[test]
fn a_failed_cli_request_keeps_the_tools_own_words_for_the_notice() {
    use crate::local_cli::CliError;
    use jargon_direct_api::ErrorCode as Code;
    let codex = RemoteService::Cli(service(Provider::Codex.route_id(), Provider::Codex));
    let RemoteService::Cli(cli) = &codex else {
        unreachable!()
    };
    assert_eq!(cli.failed(CliError::NotSignedIn).code, Code::Authentication);
    let detail = codex.failure_detail().expect("the message is kept");
    assert!(detail.contains("codex login"), "{detail}");
    assert_eq!(codex.failure_detail(), None, "read once");
    let error = cli.failed(CliError::Reported("model overloaded".into()));
    assert_eq!(error.code, Code::ProviderUnavailable);
    assert_eq!(
        codex.failure_detail().as_deref(),
        Some("Codex reported: model overloaded")
    );
    assert_eq!(
        cli.failed(CliError::RateLimited("resets 5pm".into())).code,
        Code::RateLimited
    );
    assert!(codex.failure_detail().unwrap().contains("resets 5pm"));
}

#[test]
fn cli_route_is_only_current_while_its_own_route_is_selected() {
    let claude = service(Provider::Claude.route_id(), Provider::Claude);
    assert!(claude.connection().is_ok());
    // Switching the default provider elsewhere must disconnect an in-flight CLI preview.
    claude.route.store(0, Ordering::Release);
    assert!(claude.connection().is_err());
    claude
        .route
        .store(Provider::Codex.route_id(), Ordering::Release);
    assert!(
        claude.connection().is_err(),
        "codex route must not authorise claude"
    );
}

#[test]
fn cli_budget_accepts_only_its_tokenizer_revision_and_counts_the_whole_prompt() {
    assert_eq!(
        CliBudget.count_tokens("p", "d", "s", "chatgpt-plan-v1"),
        None
    );
    let bound = CliBudget
        .count_tokens("p", "d", "s", "local-cli-v1")
        .unwrap();
    assert_eq!(bound as usize, cli_prompt("p", "d", "s").len() + 8192);
}

#[test]
fn a_failure_not_yet_sent_is_not_reported_as_possibly_charged() {
    let error = chatgpt_error(jargon_direct_api::ErrorCode::Authentication, false);
    assert!(!error.request_may_have_been_received && !error.usage_may_have_been_charged);
}

// The selected Prompt role must reach what the CLI and sign-in routes would send.

fn tax_role() -> CustomRole {
    CustomRole {
        id: "tax-advisor".into(),
        name: "Tax advisor".into(),
        prompt: "Always name the tax year and filing status.".into(),
    }
}

fn prompt_request(
    connection: Connection,
    perspective: Perspective,
    custom_role: Option<CustomRole>,
) -> ComposeRequestV1 {
    let source = RuleRef {
        source: RuleSource::Neutral,
        id: "role-wire".into(),
        revision: 1,
    };
    ComposeRequestV1 {
        identity: Identity {
            schema_version: 1,
            session_id: "role-wire".into(),
            revision_id: 1,
            generation: 1,
            attempt_id: uuid::Uuid::new_v4().to_string(),
        },
        policy: PolicyStamp {
            built_in_policy_version: POLICY_VERSION.into(),
            perspective_policy_version: jargon_compose::PERSPECTIVE_POLICY_VERSION.into(),
            workspace_policy_digest: "personal".into(),
            consent_revision: connection.model_profile_revision,
        },
        request: Request {
            reply_task: None,
            original_revision_id: 1,
            baseline_revision_id: 1,
            text: "Draft a prompt about my filing.".into(),
            clarification: None,
            intent: Intent::Prompt,
            intent_source: IntentSource::Session,
            exact_code_phrase: false,
            rewrite_expanded_prompt: false,
        },
        controls: Controls {
            mode: Mode::Jargonize,
            literal: false,
            mappings_enabled: true,
            level: Level::Low,
            perspective,
            capability_mode: CapabilityMode::Off,
            context_scope: ContextScope::Off,
            custom_role,
        },
        effective_style: EffectiveStyle {
            tone: Tone::Preserve,
            format: Format::Preserve,
            length: Length::Preserve,
            locale: "en-US".into(),
            tone_source: source.clone(),
            format_source: source.clone(),
            length_source: source.clone(),
            locale_source: source,
        },
        definitions: vec![],
        protected_spans: vec![],
        evidence: vec![],
        capabilities: vec![],
        connection,
    }
}

/// Records every spec the CLI runner would execute instead of spawning it.
#[derive(Default)]
struct Recorder(Mutex<Vec<(Vec<String>, Option<String>)>>);
impl Exec for Recorder {
    fn run(&self, spec: &Spec) -> Result<Output, CliError> {
        self.0
            .lock()
            .unwrap()
            .push((spec.args.clone(), spec.stdin.map(str::to_owned)));
        Ok(Output {
            code: Some(0),
            stdout: r#"{"type":"result","is_error":false,"result":"{}"}"#.into(),
            stderr: String::new(),
        })
    }
}

/// Prepares through the real `CliService::prepare`, then runs the prepared
/// prompt through the real `run_prompt` with a recording runner.
/// Returns (prepared prompt, preview stdin, recorded argv, recorded stdin).
fn cli_wire(
    provider: Provider,
    perspective: Perspective,
    custom_role: Option<CustomRole>,
) -> (String, String, Vec<String>, String) {
    let service = CliService {
        provider,
        route: Arc::new(AtomicU8::new(provider.route_id())),
        failure: Default::default(),
    };
    // Other tests bump the shared route revision; retry if one lands mid-prepare.
    let prepared = (0..20)
        .find_map(|_| {
            let request = prompt_request(
                crate::local_cli::connection(provider),
                perspective,
                custom_role.clone(),
            );
            service
                .prepare(&request, CancellationToken::new())
                .ok()
                .flatten()
        })
        .expect("cli route prepares a Prompt request");
    let preview: serde_json::Value = serde_json::from_str(&prepared.preview.exact_json)
        .expect("preview is the exact JSON the route reports");
    assert_eq!(preview["tools"], provider.adapter().tools.label());
    let recorder = Recorder::default();
    crate::local_cli::run_prompt(
        &recorder,
        provider,
        std::path::Path::new("/bin/true"),
        &std::env::temp_dir(),
        None,
        &prepared.prompt,
        Duration::from_secs(1),
        None,
    )
    .unwrap();
    let (args, stdin) = recorder.0.lock().unwrap().remove(0);
    (
        prepared.prompt.clone(),
        preview["stdin"].as_str().unwrap().to_owned(),
        args,
        stdin.expect("the prompt travels on stdin"),
    )
}

fn assert_cli_carries(provider: Provider, perspective: Perspective, role: Option<CustomRole>) {
    let (prompt, preview_stdin, args, stdin) = cli_wire(provider, perspective, role.clone());
    assert_eq!(preview_stdin, prompt);
    assert!(stdin.ends_with(&prompt));
    let sent_text = role
        .as_ref()
        .map(|r| r.prompt.clone())
        .unwrap_or_else(|| builtin_role_brief(perspective).unwrap().to_owned());
    assert!(stdin.contains(POLICY));
    assert!(stdin.contains(&sent_text));
    if let Some(role) = &role {
        assert!(stdin.contains(&role.name));
    }
    // The system text is stdin only, never argv.
    assert!(args.iter().all(|arg| !arg.contains(&sent_text)));
    // The role text sits before the user data envelope, not inside it.
    let data_start = stdin.rfind("\n\n{").unwrap();
    assert!(stdin.find(&sent_text).unwrap() < data_start);
    assert!(!stdin[data_start..].contains(&sent_text));
}

#[test]
fn claude_code_stdin_carries_the_builtin_prompt_role() {
    assert_cli_carries(Provider::Claude, Perspective::Lawyer, None);
}

#[test]
fn claude_code_stdin_carries_a_custom_prompt_role() {
    assert_cli_carries(Provider::Claude, Perspective::Custom, Some(tax_role()));
}

#[test]
fn codex_stdin_carries_the_builtin_and_custom_prompt_roles() {
    assert_cli_carries(Provider::Codex, Perspective::Lawyer, None);
    assert_cli_carries(Provider::Codex, Perspective::Custom, Some(tax_role()));
}

fn chatgpt_body_for(
    perspective: Perspective,
    custom_role: Option<CustomRole>,
) -> (serde_json::Value, serde_json::Value) {
    let state = Arc::new(crate::chatgpt::connected_state_for_test("synthetic-model"));
    let service = ChatgptService {
        state: state.clone(),
        route: Arc::new(AtomicU8::new(CHATGPT_ROUTE)),
    };
    let request = prompt_request(state.connection().unwrap(), perspective, custom_role);
    let prepared = service
        .prepare(&request, CancellationToken::new())
        .unwrap()
        .expect("chatgpt route prepares a Prompt request");
    let body: serde_json::Value = serde_json::from_str(&prepared.preview.exact_json).unwrap();
    // Dispatch hands `prepared.input` to the sender, which posts it verbatim as `input`.
    assert_eq!(body["input"], prepared.input);
    (body["input"].clone(), body)
}

#[test]
fn chatgpt_sign_in_developer_message_carries_the_builtin_prompt_role() {
    let (input, body) = chatgpt_body_for(Perspective::Lawyer, None);
    let brief = builtin_role_brief(Perspective::Lawyer).unwrap();
    assert_eq!(input[0]["role"], "developer");
    let system = input[0]["content"].as_str().unwrap();
    assert!(system.starts_with(POLICY));
    assert!(system.contains(brief));
    assert!(!input[1]["content"].as_str().unwrap().contains(brief));
    assert_eq!(body["store"], false);
}

fn small_png() -> Vec<u8> {
    let mut bytes = vec![];
    {
        let mut encoder = png::Encoder::new(&mut bytes, 64, 32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![127; 64 * 32 * 4]).unwrap();
    }
    bytes
}
fn chatgpt_image_request(connection: Connection, png: &[u8]) -> jargon_compose::ComposeRequestV2 {
    let revision = connection.model_profile_revision;
    let mut text = prompt_request(connection, Perspective::Auto, None);
    text.identity.schema_version = 2;
    text.request.intent = Intent::FluentWriting;
    text.request.text = "What is on this slide?".into();
    jargon_compose::ComposeRequestV2 {
        text,
        image_evidence: Some(jargon_compose::ImageEvidenceV2 {
            image_id: uuid::Uuid::new_v4().to_string(),
            mime: "image/png".into(),
            width: 64,
            height: 32,
            byte_count: png.len() as u32,
            preprocessing_revision: jargon_direct_api::IMAGE_PREPROCESSING_REVISION.into(),
            capability_profile_id: "native-chatgpt-plan".into(),
            capability_profile_revision: 1,
            consent_revision: revision,
        }),
        capability_profile_revision: 1,
        image_reply: None,
    }
}
fn chatgpt_service(image_model: Option<bool>) -> ChatgptService {
    let state = Arc::new(crate::chatgpt::connected_state_for_test("synthetic-model"));
    if let Some(supported) = image_model {
        state.mark_image_input_for_test("synthetic-model", supported);
    }
    ChatgptService {
        state,
        route: Arc::new(AtomicU8::new(CHATGPT_ROUTE)),
    }
}

/// The screenshot is in the input the ChatGPT route posts, as an `input_image` data URL,
/// and the review lists metadata only.
#[test]
fn chatgpt_sign_in_sends_the_screenshot_when_the_catalog_lists_image_input() {
    use base64::Engine;
    let service = chatgpt_service(Some(true));
    let png = small_png();
    let request = chatgpt_image_request(service.state.connection().unwrap(), &png);
    let prepared = service
        .prepare_image(
            request,
            zeroize::Zeroizing::new(png.clone()),
            CancellationToken::new(),
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap()
        .expect("an image request reaches the model");
    let parts = &prepared.input[1]["content"];
    assert_eq!(parts[0]["type"], "input_text");
    assert_eq!(parts[1]["type"], "input_image");
    assert_eq!(
        parts[1]["image_url"],
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png)
        )
    );
    assert!(prepared.preview.metadata_only);
    assert!(prepared.preview.image_metadata.is_some());
    assert!(!prepared.preview.exact_json.contains("iVBOR"));
    assert!(prepared
        .preview
        .included_classes
        .contains(&jargon_direct_api::DataClass::Image));
}

#[test]
fn chatgpt_sign_in_never_sends_an_image_for_a_model_the_catalog_does_not_list_as_vision() {
    for listed in [None, Some(false)] {
        let service = chatgpt_service(listed);
        let png = small_png();
        let request = chatgpt_image_request(service.state.connection().unwrap(), &png);
        let error = service
            .prepare_image(
                request,
                zeroize::Zeroizing::new(png),
                CancellationToken::new(),
                Instant::now() + Duration::from_secs(30),
            )
            .err()
            .expect("a text-only model cannot take the image");
        assert_eq!(
            error.code,
            jargon_direct_api::ErrorCode::UnsupportedModality
        );
    }
}

#[test]
fn chatgpt_sign_in_refuses_pixels_that_do_not_match_the_typed_metadata() {
    let service = chatgpt_service(Some(true));
    let png = small_png();
    let mut request = chatgpt_image_request(service.state.connection().unwrap(), &png);
    request.image_evidence.as_mut().unwrap().width = 65;
    assert!(service
        .prepare_image(
            request,
            zeroize::Zeroizing::new(png),
            CancellationToken::new(),
            Instant::now() + Duration::from_secs(30),
        )
        .is_err());
}

#[test]
fn chatgpt_sign_in_developer_message_carries_a_custom_role_only_there() {
    let role = tax_role();
    let (input, _) = chatgpt_body_for(Perspective::Custom, Some(role.clone()));
    let system = input[0]["content"].as_str().unwrap();
    let user = input[1]["content"].as_str().unwrap();
    assert!(system.starts_with(POLICY));
    assert!(system.contains(&role.prompt) && system.contains(&role.name));
    assert!(!user.contains(&role.prompt));
    assert!(user.contains("\"custom_role_name\":\"Tax advisor\""));
}
