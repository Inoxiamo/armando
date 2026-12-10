use armando::{
    app_paths, backends,
    config::{Config, OpenAiCompatibleConfig, RagMode},
    history,
    prompt_profiles::PromptProfiles,
};
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const DEFAULT_BASE_URL: &str = "http://127.0.0.1:1234/v1";
const DEFAULT_EMBEDDING_MODEL: &str = "text-embedding-3-small";

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
struct SavedProvider {
    name: String,
    base_url: String,
    api_key: String,
    model: String,
    embedding_model: String,
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
struct SavedProvidersFile {
    default: Option<String>,
    providers: Vec<SavedProvider>,
}

struct AppState {
    config: Mutex<Config>,
    prompt_profiles: PromptProfiles,
    saved_providers: Mutex<SavedProvidersFile>,
    dictation: Mutex<Option<VoiceRecording>>,
}

struct VoiceRecording {
    child: Child,
    path: PathBuf,
}

#[derive(serde::Serialize)]
struct TauriSettings {
    default_backend: String,
    openai_compatible: Option<OpenAiCompatibleConfig>,
    saved_providers: Vec<SavedProvider>,
    default_provider: Option<String>,
    dictation_available: bool,
    dictation_model: String,
    rag: armando::config::RagConfig,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TauriRagSettings {
    enabled: bool,
    mode: String,
    documents_folder: Option<String>,
    max_retrieved_docs: usize,
    chunk_size: usize,
    embedding_backend: Option<String>,
    embedding_model: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenAiCompatibleSettings {
    #[serde(default)]
    name: String,
    base_url: String,
    api_key: String,
    model: String,
    embedding_model: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TauriImageAttachment {
    name: String,
    mime_type: String,
    data_base64: String,
    size_bytes: usize,
}

fn saved_providers_path() -> Result<PathBuf, String> {
    app_paths::central_config_root()
        .map(|root| root.join("providers.yaml"))
        .ok_or_else(|| "Could not determine a writable provider directory".to_string())
}

fn load_saved_providers() -> Result<SavedProvidersFile, String> {
    let path = saved_providers_path()?;
    if !path.exists() {
        return Ok(SavedProvidersFile::default());
    }
    let contents = fs::read_to_string(path).map_err(|err| err.to_string())?;
    serde_yaml::from_str(&contents).map_err(|err| err.to_string())
}

fn persist_saved_providers(saved: &SavedProvidersFile) -> Result<(), String> {
    let path = saved_providers_path()?;
    let parent = path
        .parent()
        .ok_or_else(|| "Invalid provider path".to_string())?;
    fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    let contents = serde_yaml::to_string(saved).map_err(|err| err.to_string())?;
    fs::write(path, contents).map_err(|err| err.to_string())
}

fn provider_from_settings(settings: OpenAiCompatibleSettings) -> Result<SavedProvider, String> {
    let name = settings.name.trim().to_string();
    let model = settings.model.trim().to_string();
    if name.is_empty() {
        return Err("Provider name is required".to_string());
    }
    if model.is_empty() {
        return Err("Chat model is required".to_string());
    }
    Ok(SavedProvider {
        name,
        base_url: if settings.base_url.trim().is_empty() {
            DEFAULT_BASE_URL.to_string()
        } else {
            settings.base_url.trim().to_string()
        },
        api_key: settings.api_key,
        model,
        embedding_model: if settings.embedding_model.trim().is_empty() {
            DEFAULT_EMBEDDING_MODEL.to_string()
        } else {
            settings.embedding_model.trim().to_string()
        },
    })
}

fn find_provider<'a>(saved: &'a SavedProvidersFile, name: &str) -> Option<&'a SavedProvider> {
    saved
        .providers
        .iter()
        .find(|provider| provider.name == name)
}

fn config_for_provider(config: &mut Config, provider: &SavedProvider) {
    config.openai_compatible = Some(OpenAiCompatibleConfig {
        base_url: provider.base_url.clone(),
        api_key: provider.api_key.clone(),
        model: provider.model.clone(),
        embedding_model: provider.embedding_model.clone(),
    });
}

fn resolve_backend_for_config(
    requested: &str,
    config: &mut Config,
    saved: &SavedProvidersFile,
) -> Result<String, String> {
    if let Some(name) = requested.strip_prefix("profile:") {
        let provider =
            find_provider(saved, name).ok_or_else(|| "Saved provider not found".to_string())?;
        config_for_provider(config, provider);
        Ok("openai-compatible".to_string())
    } else {
        Ok(requested.to_string())
    }
}

#[tauri::command]
fn minimize_window(window: tauri::Window) -> Result<(), String> {
    window.minimize().map_err(|err| err.to_string())
}

#[tauri::command]
fn toggle_maximize_window(window: tauri::Window) -> Result<(), String> {
    if window.is_maximized().map_err(|err| err.to_string())? {
        window.unmaximize().map_err(|err| err.to_string())
    } else {
        window.maximize().map_err(|err| err.to_string())
    }
}

#[tauri::command]
fn close_window(window: tauri::Window) -> Result<(), String> {
    window.close().map_err(|err| err.to_string())
}

#[tauri::command]
fn start_window_drag(window: tauri::Window) -> Result<(), String> {
    window.start_dragging().map_err(|err| err.to_string())
}

fn command_exists(name: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {name} >/dev/null 2>&1")])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[tauri::command]
fn start_dictation(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let mut slot = state
        .dictation
        .lock()
        .map_err(|_| "Dictation lock poisoned")?;
    if slot.is_some() {
        return Err("Dictation is already recording".to_string());
    }
    let path = std::env::temp_dir().join(format!(
        "armando-tauri-dictation-{}-{}.wav",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or_default()
    ));
    let mut command = if command_exists("ffmpeg") {
        let mut command = Command::new("ffmpeg");
        command.args([
            "-y",
            "-f",
            "pulse",
            "-i",
            "default",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-acodec",
            "pcm_s16le",
        ]);
        command
    } else if command_exists("arecord") {
        let mut command = Command::new("arecord");
        command.args(["-q", "-f", "S16_LE", "-r", "16000", "-c", "1", "-t", "wav"]);
        command
    } else {
        return Err("Install ffmpeg or arecord to use dictation".to_string());
    };
    let child = command
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("Could not start microphone recording: {err}"))?;
    *slot = Some(VoiceRecording { child, path });
    Ok(())
}

#[tauri::command]
async fn stop_dictation(state: tauri::State<'_, AppState>) -> Result<String, String> {
    let recording = state
        .dictation
        .lock()
        .map_err(|_| "Dictation lock poisoned")?
        .take()
        .ok_or_else(|| "Dictation is not recording".to_string())?;
    let pid = recording.child.id().to_string();
    let _ = Command::new("kill")
        .args(["-INT", &pid])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let mut child = recording.child;
    let _ = child.wait();
    let bytes =
        fs::read(&recording.path).map_err(|err| format!("Could not read recording: {err}"))?;
    let _ = fs::remove_file(&recording.path);
    if bytes.is_empty() {
        return Err("No audio was recorded".to_string());
    }
    let config = state
        .config
        .lock()
        .map_err(|_| "Settings lock poisoned")?
        .clone();
    backends::transcribe_wav_audio(bytes, &config).await
}

#[tauri::command]
fn recent_history() -> Result<Vec<history::HistoryEntry>, String> {
    history::recent_entries().map_err(|err| err.to_string())
}

#[tauri::command]
async fn index_rag(
    backend: String,
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let mut config = state
        .config
        .lock()
        .map_err(|_| "Settings lock poisoned")?
        .clone();
    let backend = if let Some(name) = backend.strip_prefix("profile:") {
        let saved = state
            .saved_providers
            .lock()
            .map_err(|_| "Provider lock poisoned")?;
        let provider =
            find_provider(&saved, name).ok_or_else(|| "Saved provider not found".to_string())?;
        config_for_provider(&mut config, provider);
        "openai-compatible"
    } else {
        backend.as_str()
    };
    let stats = backends::index_rag_documents(backend, &config).await?;
    serde_json::to_value(stats).map_err(|err| err.to_string())
}

#[tauri::command]
fn rag_status(backend: String, state: tauri::State<'_, AppState>) -> Result<Value, String> {
    let mut config = state
        .config
        .lock()
        .map_err(|_| "Settings lock poisoned")?
        .clone();
    let saved = state
        .saved_providers
        .lock()
        .map_err(|_| "Provider lock poisoned")?;
    let backend = resolve_backend_for_config(&backend, &mut config, &saved)?;
    let status = armando::rag::RagSystem::new(config.rag.clone())
        .index_status(&backend, &config)
        .map_err(|err| err.to_string())?;
    serde_json::to_value(status).map_err(|err| err.to_string())
}

#[tauri::command]
fn clear_rag(backend: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let mut config = state
        .config
        .lock()
        .map_err(|_| "Settings lock poisoned")?
        .clone();
    let saved = state
        .saved_providers
        .lock()
        .map_err(|_| "Provider lock poisoned")?;
    let backend = resolve_backend_for_config(&backend, &mut config, &saved)?;
    armando::rag::RagSystem::new(config.rag.clone())
        .clear_index(&backend, &config)
        .map_err(|err| err.to_string())
}

#[tauri::command]
fn choose_rag_folder() -> Option<String> {
    rfd::FileDialog::new()
        .pick_folder()
        .map(|path| path.display().to_string())
}

#[tauri::command]
fn save_rag_settings(
    settings: TauriRagSettings,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let mut config = state.config.lock().map_err(|_| "Settings lock poisoned")?;
    config.rag.enabled = settings.enabled;
    config.rag.mode = match settings.mode.as_str() {
        "keyword" => RagMode::Keyword,
        "hybrid" => RagMode::Hybrid,
        _ => RagMode::Vector,
    };
    config.rag.documents_folder = settings
        .documents_folder
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from);
    config.rag.max_retrieved_docs = settings.max_retrieved_docs.clamp(1, 20);
    config.rag.chunk_size = settings.chunk_size.clamp(128, 20_000);
    config.rag.embedding_backend = settings
        .embedding_backend
        .filter(|value| !value.trim().is_empty());
    config.rag.embedding_model = settings
        .embedding_model
        .filter(|value| !value.trim().is_empty());
    config.save().map_err(|err| err.to_string())
}

#[tauri::command]
fn settings(state: tauri::State<'_, AppState>) -> Result<Value, String> {
    let config = state.config.lock().map_err(|_| "Settings lock poisoned")?;
    let saved = state
        .saved_providers
        .lock()
        .map_err(|_| "Provider lock poisoned")?;
    serde_json::to_value(TauriSettings {
        default_backend: config.default_backend.clone(),
        openai_compatible: config.openai_compatible.clone(),
        saved_providers: saved.providers.clone(),
        default_provider: saved.default.clone(),
        dictation_available: config
            .chatgpt
            .as_ref()
            .is_some_and(|provider| !provider.api_key.trim().is_empty()),
        dictation_model: config
            .chatgpt
            .as_ref()
            .map(|provider| provider.dictation_model.clone())
            .unwrap_or_else(|| "whisper-1".to_string()),
        rag: config.rag.clone(),
    })
    .map_err(|err| err.to_string())
}

#[tauri::command]
fn save_openai_compatible(
    settings: OpenAiCompatibleSettings,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let mut config = state.config.lock().map_err(|_| "Settings lock poisoned")?;
    config.openai_compatible = Some(OpenAiCompatibleConfig {
        base_url: if settings.base_url.trim().is_empty() {
            "http://127.0.0.1:1234/v1".to_string()
        } else {
            settings.base_url.trim().to_string()
        },
        api_key: settings.api_key,
        model: settings.model.trim().to_string(),
        embedding_model: if settings.embedding_model.trim().is_empty() {
            "text-embedding-3-small".to_string()
        } else {
            settings.embedding_model.trim().to_string()
        },
    });
    config.save().map_err(|err| err.to_string())
}

#[tauri::command]
fn save_provider(
    settings: OpenAiCompatibleSettings,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let provider = provider_from_settings(settings)?;
    let mut saved = state
        .saved_providers
        .lock()
        .map_err(|_| "Provider lock poisoned")?;
    if let Some(existing) = saved
        .providers
        .iter_mut()
        .find(|existing| existing.name == provider.name)
    {
        *existing = provider;
    } else {
        saved.providers.push(provider);
    }
    persist_saved_providers(&saved)
}

#[tauri::command]
fn save_dictation_model(model: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let model = model.trim();
    if model.is_empty() {
        return Err("Dictation model is required".to_string());
    }
    let mut config = state.config.lock().map_err(|_| "Settings lock poisoned")?;
    let chatgpt = config
        .chatgpt
        .get_or_insert_with(|| armando::config::ChatGptConfig {
            api_key: String::new(),
            model: "gpt-4o-mini".to_string(),
            dictation_model: "whisper-1".to_string(),
        });
    chatgpt.dictation_model = model.to_string();
    config.save().map_err(|err| err.to_string())
}

#[tauri::command]
async fn verify_dictation_model(
    model: String,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    let config = state
        .config
        .lock()
        .map_err(|_| "Settings lock poisoned")?
        .clone();
    backends::verify_available_model("chatgpt", &config, model.trim()).await
}

#[tauri::command]
fn set_default_provider(
    name: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let mut saved = state
        .saved_providers
        .lock()
        .map_err(|_| "Provider lock poisoned")?;
    if let Some(name) = name.as_deref().filter(|name| !name.trim().is_empty()) {
        if find_provider(&saved, name).is_none() {
            return Err("Saved provider not found".to_string());
        }
        saved.default = Some(name.to_string());
    } else {
        saved.default = None;
    }
    persist_saved_providers(&saved)
}

#[tauri::command]
async fn ask(
    prompt: String,
    backend: Option<String>,
    mode: Option<String>,
    images: Option<Vec<TauriImageAttachment>>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let mut config = state
        .config
        .lock()
        .map_err(|_| "Settings lock poisoned")?
        .clone();
    let requested_backend = match backend {
        Some(backend) => backend,
        None => state
            .saved_providers
            .lock()
            .map_err(|_| "Provider lock poisoned")?
            .default
            .clone()
            .map(|name| format!("profile:{name}"))
            .unwrap_or_else(|| config.default_backend.clone()),
    };
    let saved_provider = requested_backend.strip_prefix("profile:").and_then(|name| {
        state
            .saved_providers
            .lock()
            .ok()
            .and_then(|saved| find_provider(&saved, name).cloned())
    });
    let backend = if let Some(provider) = saved_provider {
        config_for_provider(&mut config, &provider);
        "openai-compatible"
    } else {
        requested_backend.as_str()
    };
    let mode = match mode.as_deref() {
        Some("generic") => backends::PromptMode::GenericQuestion,
        _ => backends::PromptMode::TextAssist,
    };
    let input = backends::QueryInput {
        prompt,
        images: images
            .unwrap_or_default()
            .into_iter()
            .map(|image| backends::ImageAttachment {
                name: image.name,
                mime_type: image.mime_type,
                data_base64: image.data_base64,
                size_bytes: image.size_bytes,
            })
            .collect(),
        conversation: Vec::new(),
        active_window_context: None,
    };
    let progress: backends::ResponseProgressSink = Arc::new(move |progress| {
        let payload = match progress {
            backends::ResponseProgress::Chunk(text) => {
                serde_json::json!({ "kind": "chunk", "text": text })
            }
            backends::ResponseProgress::PullStatus(text, fraction) => {
                serde_json::json!({ "kind": "status", "text": text, "fraction": fraction })
            }
        };
        let _ = tauri::Emitter::emit(&app, "query-progress", payload);
    });
    Ok(backends::query(
        backend,
        &input,
        &config,
        &state.prompt_profiles,
        mode,
        Some(progress),
    )
    .await)
}

#[tauri::command]
async fn models(backend: String, state: tauri::State<'_, AppState>) -> Result<Vec<String>, String> {
    let mut config = state
        .config
        .lock()
        .map_err(|_| "Settings lock poisoned")?
        .clone();
    let backend = if let Some(name) = backend.strip_prefix("profile:") {
        let provider = state
            .saved_providers
            .lock()
            .map_err(|_| "Provider lock poisoned")?;
        let provider =
            find_provider(&provider, name).ok_or_else(|| "Saved provider not found".to_string())?;
        config_for_provider(&mut config, provider);
        "openai-compatible"
    } else {
        backend.as_str()
    };
    backends::fetch_available_models(backend, &config).await
}

fn main() -> anyhow::Result<()> {
    env_logger::init();
    let config = Config::load()?;
    let prompt_profiles = PromptProfiles::load(&config)?;
    let saved_providers = load_saved_providers().map_err(|err| anyhow::anyhow!(err))?;
    tauri::Builder::default()
        .manage(AppState {
            config: Mutex::new(config),
            prompt_profiles,
            saved_providers: Mutex::new(saved_providers),
            dictation: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            ask,
            models,
            settings,
            save_openai_compatible,
            save_provider,
            save_dictation_model,
            verify_dictation_model,
            set_default_provider,
            minimize_window,
            toggle_maximize_window,
            close_window,
            start_window_drag,
            recent_history,
            index_rag,
            rag_status,
            clear_rag,
            choose_rag_folder,
            save_rag_settings,
            start_dictation,
            stop_dictation
        ])
        .run(tauri::generate_context!("tauri.conf.json"))
        .map_err(|err| anyhow::anyhow!("Tauri error: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_profiles_require_a_name_and_model() {
        let error = provider_from_settings(OpenAiCompatibleSettings {
            name: "".to_string(),
            base_url: String::new(),
            api_key: String::new(),
            model: "local-model".to_string(),
            embedding_model: String::new(),
        })
        .expect_err("unnamed providers must be rejected");
        assert_eq!(error, "Provider name is required");
    }

    #[test]
    fn saved_provider_lookup_is_exact() {
        let saved = SavedProvidersFile {
            default: Some("LM Studio".to_string()),
            providers: vec![SavedProvider {
                name: "LM Studio".to_string(),
                ..SavedProvider::default()
            }],
        };
        assert!(find_provider(&saved, "LM Studio").is_some());
        assert!(find_provider(&saved, "lm studio").is_none());
    }
}
