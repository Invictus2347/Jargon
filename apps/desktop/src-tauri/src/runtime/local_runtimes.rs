//! Ollama and LM Studio on this Mac: which are installed, which are answering, and
//! the one thing Jargon may do about it, start an installed one when the user clicks.
//!
//! Nothing here downloads a model. A runtime with no models gets the exact command
//! the user can run themselves.
use super::*;
use jargon_domain::composition_contract::LocalRuntimeId;
use jargon_local_endpoint::{EndpointError, Runtime as Local};
use jargon_sync::CancellationToken as ComposeCancel;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn from_id(id: LocalRuntimeId) -> Local {
    match id {
        LocalRuntimeId::Ollama => Local::Ollama,
        LocalRuntimeId::LmStudio => Local::LmStudio,
    }
}
fn slug(runtime: Local) -> &'static str {
    match runtime {
        Local::Ollama => "ollama",
        Local::LmStudio => "lm_studio",
    }
}

/// Where each runtime's command-line program lives. A GUI app's PATH is minimal, so
/// these are absolute: Homebrew and the installer for Ollama, LM Studio's own `lms`.
fn program_candidates(runtime: Local) -> Vec<PathBuf> {
    match runtime {
        Local::Ollama => vec![
            "/opt/homebrew/bin/ollama".into(),
            "/usr/local/bin/ollama".into(),
            "/Applications/Ollama.app/Contents/Resources/ollama".into(),
        ],
        Local::LmStudio => std::env::var_os("HOME")
            .map(|home| vec![PathBuf::from(home).join(".lmstudio/bin/lms")])
            .unwrap_or_default(),
    }
}
fn program(runtime: Local) -> Option<PathBuf> {
    program_candidates(runtime)
        .into_iter()
        .find(|path| path.is_file())
}
fn app_installed(runtime: Local) -> bool {
    let bundle = match runtime {
        Local::Ollama => "/Applications/Ollama.app",
        Local::LmStudio => "/Applications/LM Studio.app",
    };
    std::path::Path::new(bundle).is_dir()
}

/// One runtime's entry in the Providers page. `models` is empty unless it is running.
fn entry(
    runtime: Option<Local>,
    name: &str,
    origin: &str,
    answer: Result<jargon_local_endpoint::ServerInfo, EndpointError>,
) -> Option<Value> {
    let installed = runtime.is_some_and(|r| program(r).is_some() || app_installed(r));
    let can_start = runtime.is_some_and(|r| program(r).is_some());
    let (state, models) = match answer {
        Ok(info) => ("running", info.models),
        // A typed address that does not answer is not a runtime we know how to start.
        Err(_) if runtime.is_none() => return None,
        Err(_) if installed => ("stopped", vec![]),
        Err(_) => ("not_installed", vec![]),
    };
    Some(json!({
        "name": name,
        "runtime": runtime.map(slug),
        "origin": origin,
        "state": state,
        "installed": installed,
        "canStart": can_start && state == "stopped",
        "models": models,
        "recommended": runtime.map(|r| r.recommended_model()),
        "pullCommand": runtime.map(|r| r.pull_command()),
    }))
}

/// Why a typed address cannot be used. Its text is shown to the user as written.
#[derive(Debug, PartialEq, Eq)]
enum AddressProblem {
    NotOnThisMac,
    NotCompatible,
    NeedsApiKey,
}
impl std::fmt::Display for AddressProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotOnThisMac => "Use an address on this Mac, like http://127.0.0.1:1234.",
            Self::NotCompatible => {
                "Something answered at that address, but not as an OpenAI-compatible server. \
                 Check the address and port."
            }
            Self::NeedsApiKey => {
                "That server needs an API key, and Jargon does not send one to local servers."
            }
        })
    }
}
/// A typed address is a mistake when it is not on this Mac, or when something
/// answers but is not a server Jargon can talk to. An address that does not answer,
/// or that fails with a server error, is not a mistake: the server may simply not
/// be ready yet. Every error is named so that a new one has to be decided here.
fn address_problem(
    answer: &Result<jargon_local_endpoint::ServerInfo, EndpointError>,
) -> Option<AddressProblem> {
    let Err(error) = answer else { return None };
    match error {
        EndpointError::InvalidOrigin => Some(AddressProblem::NotOnThisMac),
        EndpointError::HttpStatus(401 | 403) => Some(AddressProblem::NeedsApiKey),
        EndpointError::UnsupportedProtocol
        | EndpointError::UnsupportedEncoding
        | EndpointError::MalformedResponse
        | EndpointError::ResponseTooLarge
        | EndpointError::RedirectRejected
        | EndpointError::NotJson => Some(AddressProblem::NotCompatible),
        EndpointError::HttpStatus(status) if *status < 500 => Some(AddressProblem::NotCompatible),
        EndpointError::HttpStatus(_)
        | EndpointError::ServerUnavailable
        | EndpointError::ConnectionLost
        | EndpointError::Timeout
        | EndpointError::Cancelled
        | EndpointError::InvalidInput
        | EndpointError::Disconnected
        | EndpointError::UnsupportedContext
        | EndpointError::ModelChanged
        | EndpointError::TokenizerChanged
        | EndpointError::ReservedTokenSyntax
        | EndpointError::RequestTooLarge
        | EndpointError::TruncatedResponse
        | EndpointError::TokenCountMismatch
        | EndpointError::Compile(_)
        | EndpointError::Internal => None,
    }
}

/// Looks at Ollama and LM Studio's default addresses, or at one typed address.
pub(super) async fn discover(
    service: Arc<jargon_local_endpoint::LocalEndpointService>,
    manual: Option<String>,
) -> Result<Value, String> {
    let candidates: Vec<(Option<Local>, String, String)> = match manual {
        Some(origin) => {
            let runtime = Local::from_origin(&origin);
            let name = runtime.map_or("Local server", Local::name).to_owned();
            vec![(runtime, name, origin)]
        }
        None => Local::ALL
            .into_iter()
            .map(|r| (Some(r), r.name().to_owned(), r.default_origin().to_owned()))
            .collect(),
    };
    let explicit = candidates.len() == 1;
    let mut probes = tokio::task::JoinSet::new();
    for (index, (runtime, name, origin)) in candidates.into_iter().enumerate() {
        let service = service.clone();
        probes.spawn(async move {
            let answer = service.inspect(&origin, ComposeCancel::new()).await;
            (index, runtime, name, origin, answer)
        });
    }
    let mut found = Vec::new();
    while let Some(done) = probes.join_next().await {
        let (index, runtime, name, origin, answer) =
            done.map_err(|_| "Could not check servers.")?;
        if let Some(problem) = explicit.then(|| address_problem(&answer)).flatten() {
            return Err(problem.to_string());
        }
        if let Some(server) = entry(runtime, &name, &origin, answer) {
            found.push((index, server));
        }
    }
    found.sort_by_key(|(index, _)| *index);
    let servers: Vec<Value> = found.into_iter().map(|(_, server)| server).collect();
    Ok(json!({ "servers": servers }))
}

/// Starts an installed runtime. `ollama serve` keeps running after Jargon quits, as
/// it would had the user typed it; the model is kept for 30 minutes by default. LM
/// Studio's `lms server start` returns once the server is up.
pub(super) async fn start(id: LocalRuntimeId) -> Result<(), String> {
    let runtime = from_id(id);
    let program = program(runtime).ok_or_else(|| {
        format!(
            "{} has no command-line program Jargon can start. Open {} and start its server.",
            runtime.name(),
            runtime.name()
        )
    })?;
    let name = runtime.name();
    tauri::async_runtime::spawn_blocking(move || {
        let mut command = Command::new(program);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match runtime {
            Local::Ollama => {
                use std::os::unix::process::CommandExt;
                command
                    .arg("serve")
                    .env("OLLAMA_KEEP_ALIVE", jargon_local_endpoint::KEEP_ALIVE)
                    // Its own process group: closing Jargon must not stop the user's server.
                    .process_group(0);
                let mut child = command
                    .spawn()
                    .map_err(|_| format!("Could not start {name}."))?;
                // Reap it if it exits (for instance, because the port is taken).
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok(())
            }
            Local::LmStudio => {
                command.args(["server", "start"]);
                let mut child = command
                    .spawn()
                    .map_err(|_| format!("Could not start {name}."))?;
                let deadline = std::time::Instant::now() + Duration::from_secs(25);
                loop {
                    match child.try_wait() {
                        Ok(Some(status)) if status.success() => return Ok(()),
                        Ok(Some(_)) => return Err(format!("{name} could not start its server.")),
                        Ok(None) if std::time::Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        _ => {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Err(format!("{name} took too long to start its server."));
                        }
                    }
                }
            }
        }
    })
    .await
    .map_err(|_| "Could not start the server.".to_string())?
}

impl Runtime {
    /// Whether a local server is connected and is the rewriter.
    pub(super) fn local_rewriter_ready(&self) -> bool {
        self.local_endpoint.connection().is_ok()
    }
    /// Asks the connected local server to have its model loaded and kept loaded.
    /// Fire and forget: a failure only means the first rewrite pays for the load.
    pub(crate) fn warm_local(&self) {
        if self.rewrite_route_id() != 0 || !self.local_rewriter_ready() {
            return;
        }
        let service = self.local_endpoint.clone();
        tauri::async_runtime::spawn(async move {
            let _ = service.warm_up(ComposeCancel::new()).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jargon_local_endpoint::{LocalModel, ServerInfo, ServerKind};

    fn running(models: Vec<LocalModel>) -> Result<ServerInfo, EndpointError> {
        Ok(ServerInfo {
            kind: ServerKind::Ollama,
            models,
        })
    }

    #[test]
    fn a_running_server_lists_its_models_and_the_exact_pull_command() {
        let model = LocalModel {
            id: "gemma3:4b".into(),
        };
        let value = entry(
            Some(Local::Ollama),
            "Ollama",
            Local::Ollama.default_origin(),
            running(vec![model]),
        )
        .unwrap();
        assert_eq!(value["state"], "running");
        assert_eq!(value["canStart"], false);
        assert_eq!(value["models"][0]["id"], "gemma3:4b");
        assert!(value["models"][0].get("vision").is_none());
        assert_eq!(value["runtime"], "ollama");
        assert_eq!(value["pullCommand"], "ollama pull qwen2.5:3b");
        assert_eq!(value["recommended"], "qwen2.5:3b");
    }

    #[test]
    fn a_running_server_with_no_models_is_running_with_an_empty_list() {
        let value = entry(
            Some(Local::LmStudio),
            "LM Studio",
            Local::LmStudio.default_origin(),
            running(vec![]),
        )
        .unwrap();
        assert_eq!(value["state"], "running");
        assert_eq!(value["models"], serde_json::json!([]));
        assert_eq!(value["pullCommand"], "lms get qwen2.5-3b-instruct");
    }

    #[test]
    fn a_known_app_that_does_not_answer_is_stopped_or_not_installed_never_running() {
        let value = entry(
            Some(Local::Ollama),
            "Ollama",
            Local::Ollama.default_origin(),
            Err(EndpointError::ServerUnavailable),
        )
        .unwrap();
        let state = value["state"].as_str().unwrap();
        assert!(matches!(state, "stopped" | "not_installed"), "{state}");
        // Only an installed app with a program Jargon knows can be started.
        assert_eq!(
            value["canStart"],
            state == "stopped" && program(Local::Ollama).is_some()
        );
        assert_eq!(value["models"], serde_json::json!([]));
    }

    #[test]
    fn a_typed_address_that_does_not_answer_is_not_listed() {
        assert!(entry(
            None,
            "Local server",
            "http://127.0.0.1:8000",
            Err(EndpointError::ServerUnavailable)
        )
        .is_none());
    }

    #[test]
    fn only_a_typed_address_that_is_off_this_mac_or_answers_wrongly_is_a_problem() {
        let problem = |error| address_problem(&Err(error));
        assert_eq!(
            problem(EndpointError::InvalidOrigin),
            Some(AddressProblem::NotOnThisMac)
        );
        for error in [
            EndpointError::UnsupportedProtocol,
            EndpointError::MalformedResponse,
            EndpointError::HttpStatus(400),
        ] {
            assert_eq!(problem(error), Some(AddressProblem::NotCompatible));
        }
        for status in [401, 403] {
            assert_eq!(
                problem(EndpointError::HttpStatus(status)),
                Some(AddressProblem::NeedsApiKey)
            );
        }
        for error in [
            EndpointError::HttpStatus(500),
            EndpointError::HttpStatus(502),
            EndpointError::ServerUnavailable,
            EndpointError::ConnectionLost,
            EndpointError::Timeout,
            EndpointError::Cancelled,
        ] {
            assert_eq!(problem(error), None);
        }
        assert_eq!(address_problem(&running(vec![])), None);
    }

    /// Answers every request on a loopback port with `/v1/models` = `models`.
    async fn server_listing(models: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tauri::async_runtime::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tauri::async_runtime::spawn(async move {
                    let mut request = vec![0u8; 4096];
                    let n = stream.read(&mut request).await.unwrap_or(0);
                    let found = request[..n].starts_with(b"GET /v1/models ");
                    let reply = if found {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                             Content-Length: {}\r\nConnection: close\r\n\r\n{models}",
                            models.len()
                        )
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .into()
                    };
                    stream.write_all(reply.as_bytes()).await.ok();
                });
            }
        });
        origin
    }
    fn discover_at(origin: String) -> Result<Value, String> {
        let service = Arc::new(jargon_local_endpoint::LocalEndpointService::new().unwrap());
        tauri::async_runtime::block_on(discover(service, Some(origin)))
    }

    #[test]
    fn a_typed_address_that_answers_without_a_model_list_is_an_error_not_an_empty_list() {
        let origin = tauri::async_runtime::block_on(server_listing(r#"{"status":"ok"}"#));
        assert_eq!(
            discover_at(origin),
            Err(AddressProblem::NotCompatible.to_string())
        );
    }

    #[test]
    fn a_typed_address_that_serves_a_model_list_is_listed() {
        let origin = tauri::async_runtime::block_on(server_listing(
            r#"{"data":[{"id":"my-model"},{"id":"text-embedding-3"}]}"#,
        ));
        let found = discover_at(origin.clone()).unwrap();
        let server = &found["servers"][0];
        assert_eq!(server["origin"], origin);
        assert_eq!(server["state"], "running");
        assert_eq!(server["models"].as_array().unwrap().len(), 1);
        assert_eq!(server["models"][0]["id"], "my-model");
    }

    #[test]
    fn nothing_starts_without_a_known_program_path() {
        for runtime in Local::ALL {
            for candidate in program_candidates(runtime) {
                assert!(candidate.is_absolute(), "{candidate:?}");
            }
        }
    }
}
