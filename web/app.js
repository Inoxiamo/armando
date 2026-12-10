const invoke = window.__TAURI__?.core?.invoke;
const prompt = document.querySelector('#prompt');
const backend = document.querySelector('#backend');
const mode = document.querySelector('#mode');
const send = document.querySelector('#send');
const status = document.querySelector('#status');
const response = document.querySelector('#response');
const copy = document.querySelector('#copy');
const providerName = document.querySelector('#provider-name');
const baseUrl = document.querySelector('#base-url');
const apiKey = document.querySelector('#api-key');
const model = document.querySelector('#model');
const embeddingModel = document.querySelector('#embedding-model');
const dictationModel = document.querySelector('#dictation-model');
const saveProvider = document.querySelector('#save-provider');
const defaultProvider = document.querySelector('#default-provider');
const dragSpace = document.querySelector('.drag-space');
const topbar = document.querySelector('.topbar');
const shell = document.querySelector('.shell');
const workspace = document.querySelector('.workspace');
const providerDialog = document.querySelector('#provider-settings');
const knowledgeDialog = document.querySelector('#knowledge-dialog');
const attachmentInput = document.querySelector('#attachments');
const attachmentCount = document.querySelector('#attachment-count');
const history = document.querySelector('#history');
const knowledgeSummary = document.querySelector('#knowledge-summary');
const knowledgeState = document.querySelector('#knowledge-state');
const knowledgeCount = document.querySelector('#knowledge-count');
const ragFolder = document.querySelector('#rag-folder');
const ragMode = document.querySelector('#rag-mode');
const ragBackend = document.querySelector('#rag-backend');
const ragModel = document.querySelector('#rag-model');
const ragMax = document.querySelector('#rag-max');
const ragEnabled = document.querySelector('#rag-enabled');
const dictationStatus = document.querySelector('#dictation-status');
const attachments = [];
const listen = window.__TAURI__?.event?.listen;
let dictating = false;
let streamedResponse = '';
let dictationAvailable = false;
let ragChunkSize = 1200;
const savedProviders = new Map();

function savedProfileName() { return backend.value.startsWith('profile:') ? backend.value.slice(8) : null; }
function loadProviderFields(provider) {
  providerName.value = provider?.name || '';
  baseUrl.value = provider?.base_url || '';
  apiKey.value = provider?.api_key || '';
  model.value = provider?.model || '';
  embeddingModel.value = provider?.embedding_model || '';
}
function updateDictationState() {
  const button = document.querySelector('#dictate');
  const enabled = dictationAvailable && backend.value === 'chatgpt';
  button.disabled = !enabled;
  button.dataset.tooltip = enabled ? 'Dictate' : 'Dictate requires ChatGPT transcription';
}
function populateProviders(settings) {
  savedProviders.clear();
  backend.querySelector('optgroup[data-saved]')?.remove();
  const profiles = settings.saved_providers || [];
  if (!profiles.length) return;
  const group = document.createElement('optgroup');
  group.dataset.saved = 'true';
  group.label = 'Saved providers';
  for (const profile of profiles) {
    savedProviders.set(profile.name, profile);
    const option = document.createElement('option');
    option.value = `profile:${profile.name}`;
    option.textContent = profile.name;
    group.append(option);
  }
  backend.append(group);
}
function loadRagFields(rag) {
  ragFolder.value = rag?.documents_folder || '';
  ragMode.value = rag?.mode || 'vector';
  ragBackend.value = rag?.embedding_backend || 'ollama';
  ragModel.value = rag?.embedding_model || '';
  ragMax.value = rag?.max_retrieved_docs || 4;
  ragChunkSize = rag?.chunk_size || 1200;
  ragEnabled.checked = Boolean(rag?.enabled);
}
function updateKnowledgeStatus(status) {
  if (!status?.database_exists || !status.indexed_chunks) {
    knowledgeState.textContent = ragFolder.value ? 'Needs indexing' : 'Not configured';
    knowledgeCount.textContent = '';
    knowledgeSummary.textContent = ragFolder.value ? 'Needs indexing' : 'Not configured';
    return;
  }
  const count = `${status.indexed_files} files · ${status.indexed_chunks} chunks`;
  knowledgeState.textContent = 'Ready';
  knowledgeCount.textContent = count;
  knowledgeSummary.textContent = count;
}
async function refreshKnowledgeStatus() {
  if (!invoke) return;
  try { updateKnowledgeStatus(await invoke('rag_status', { backend: backend.value })); }
  catch (error) { knowledgeState.textContent = `Unavailable: ${String(error)}`; knowledgeSummary.textContent = 'Error'; }
}
async function loadSettings() {
  if (!invoke) return;
  try {
    const settings = await invoke('settings');
    populateProviders(settings);
    dictationAvailable = false;
    dictationModel.value = settings.dictation_model || 'whisper-1';
    dictationStatus.textContent = settings.dictation_available ? 'Verify the model before dictating.' : 'Configure ChatGPT and verify a model.';
    const selected = settings.default_provider ? `profile:${settings.default_provider}` : settings.default_backend;
    if ([...backend.options].some((option) => option.value === selected)) backend.value = selected;
    loadProviderFields(savedProviders.get(savedProfileName()) || settings.openai_compatible);
    loadRagFields(settings.rag);
    updateDictationState();
    await refreshHistory();
    await refreshKnowledgeStatus();
  } catch (error) { status.textContent = `Settings unavailable: ${String(error)}`; }
}
async function refreshHistory() {
  if (!invoke) return;
  try {
    const entries = await invoke('recent_history');
    history.replaceChildren();
    for (const entry of entries.slice(0, 8)) {
      const item = document.createElement('button');
      item.className = 'history-item';
      item.type = 'button';
      item.textContent = entry.prompt;
      item.title = `Use ${entry.prompt}`;
      item.addEventListener('click', () => { prompt.value = entry.prompt; prompt.focus(); });
      history.append(item);
    }
    if (!entries.length) history.textContent = 'No recent requests.';
  } catch (error) { history.textContent = `History unavailable: ${String(error)}`; }
}
function fileAsAttachment(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve({ name: file.name, mimeType: file.type, dataBase64: String(reader.result).split(',')[1], sizeBytes: file.size });
    reader.onerror = reject;
    reader.readAsDataURL(file);
  });
}
async function submit() {
  const value = prompt.value.trim();
  if (!value && !attachments.length) return;
  if (!invoke) { status.textContent = 'Tauri runtime not available'; return; }
  send.disabled = true; status.textContent = 'Thinking…'; response.textContent = ''; streamedResponse = '';
  try {
    response.textContent = await invoke('ask', { prompt: value, backend: backend.value, mode: mode.value, images: attachments });
    status.textContent = 'Ready';
    await refreshHistory();
  } catch (error) { response.textContent = String(error); status.textContent = 'Request failed'; }
  finally { send.disabled = false; }
}
send.addEventListener('click', submit);
backend.addEventListener('change', () => {
  const profile = savedProviders.get(savedProfileName());
  loadProviderFields(profile);
  if (backend.value === 'openai-compatible' || profile) providerDialog.showModal();
  updateDictationState();
  refreshKnowledgeStatus();
});
prompt.addEventListener('keydown', (event) => { if ((event.metaKey || event.ctrlKey) && event.key === 'Enter') submit(); });
copy.addEventListener('click', async () => { await navigator.clipboard.writeText(response.textContent); status.textContent = 'Copied'; });
attachmentInput.addEventListener('change', async () => {
  try {
    attachments.splice(0, attachments.length, ...(await Promise.all([...attachmentInput.files].map(fileAsAttachment))));
    attachmentCount.textContent = attachments.length ? `${attachments.length} attached` : '';
  } catch (error) { status.textContent = `Attachment failed: ${String(error)}`; }
});
document.querySelector('#paste-image').addEventListener('click', async () => {
  try {
    const items = await navigator.clipboard.read();
    const image = items.flatMap((item) => item.types.filter((type) => type.startsWith('image/')).map((type) => item.getType(type))).shift();
    if (!image) throw new Error('No image in clipboard');
    const blob = await image;
    attachments.push({ name: 'clipboard-image', mimeType: blob.type, dataBase64: String(await new Promise((resolve, reject) => { const reader = new FileReader(); reader.onload = () => resolve(reader.result); reader.onerror = reject; reader.readAsDataURL(blob); })).split(',')[1], sizeBytes: blob.size });
    attachmentCount.textContent = `${attachments.length} attached`;
  } catch (error) { status.textContent = `Clipboard unavailable: ${String(error)}`; }
});
document.querySelector('#dictate').addEventListener('click', async () => {
  const button = document.querySelector('#dictate');
  try {
    if (!dictating) {
      await invoke('start_dictation'); dictating = true; button.textContent = 'Stop'; status.textContent = 'Recording…';
    } else {
      button.disabled = true; const text = await invoke('stop_dictation');
      prompt.value = `${prompt.value}${prompt.value ? ' ' : ''}${text}`; dictating = false; button.textContent = 'Dictate'; status.textContent = 'Ready';
    }
  } catch (error) { dictating = false; button.textContent = 'Dictate'; status.textContent = `Dictation failed: ${String(error)}`; }
  finally { button.disabled = false; }
});
saveProvider.addEventListener('click', async () => {
  if (!invoke) return;
  saveProvider.disabled = true;
  try {
    await invoke('save_provider', { settings: { name: providerName.value, baseUrl: baseUrl.value, apiKey: apiKey.value, model: model.value, embeddingModel: embeddingModel.value } });
    await loadSettings();
    backend.value = `profile:${providerName.value.trim()}`;
    status.textContent = 'Provider saved';
  } catch (error) { status.textContent = `Save failed: ${String(error)}`; }
  finally { saveProvider.disabled = false; }
});
defaultProvider.addEventListener('click', async () => {
  if (!invoke) return;
  try {
    await invoke('set_default_provider', { name: savedProfileName() });
    status.textContent = savedProfileName() ? 'Default provider set' : 'Default provider cleared';
  } catch (error) { status.textContent = `Default failed: ${String(error)}`; }
});
document.querySelector('#open-provider-settings').addEventListener('click', () => providerDialog.showModal());
document.querySelector('#close-provider-settings').addEventListener('click', () => providerDialog.close());
document.querySelector('#open-knowledge').addEventListener('click', () => knowledgeDialog.showModal());
document.querySelector('#close-knowledge').addEventListener('click', () => knowledgeDialog.close());
document.querySelector('#browse-rag').addEventListener('click', async () => {
  const folder = await invoke?.('choose_rag_folder');
  if (folder) ragFolder.value = folder;
});
document.querySelector('#save-rag').addEventListener('click', async () => {
  if (!invoke) return;
  try {
    await invoke('save_rag_settings', { settings: {
      enabled: ragEnabled.checked,
      mode: ragMode.value,
      documentsFolder: ragFolder.value,
      maxRetrievedDocs: Number(ragMax.value),
      chunkSize: ragChunkSize,
      embeddingBackend: ragBackend.value,
      embeddingModel: ragModel.value,
    }});
    status.textContent = 'Knowledge settings saved';
    await loadSettings();
  } catch (error) { status.textContent = `Knowledge save failed: ${String(error)}`; }
});
document.querySelector('#reindex-rag').addEventListener('click', async () => {
  if (!invoke) return;
  knowledgeState.textContent = 'Indexing…';
  try {
    await invoke('save_rag_settings', { settings: { enabled: ragEnabled.checked, mode: ragMode.value, documentsFolder: ragFolder.value, maxRetrievedDocs: Number(ragMax.value), chunkSize: ragChunkSize, embeddingBackend: ragBackend.value, embeddingModel: ragModel.value } });
    await invoke('index_rag', { backend: backend.value });
    await refreshKnowledgeStatus();
  } catch (error) { knowledgeState.textContent = `Index failed: ${String(error)}`; }
});
document.querySelector('#clear-rag').addEventListener('click', async () => {
  if (!invoke || !window.confirm('Clear the local knowledge index? Documents will not be deleted.')) return;
  try { await invoke('clear_rag', { backend: backend.value }); await refreshKnowledgeStatus(); }
  catch (error) { knowledgeState.textContent = `Clear failed: ${String(error)}`; }
});
document.querySelector('#verify-dictation').addEventListener('click', async () => {
  if (!invoke) return;
  dictationStatus.textContent = 'Checking model…';
  try {
    const available = await invoke('verify_dictation_model', { model: dictationModel.value.trim() });
    dictationAvailable = Boolean(available);
    dictationStatus.textContent = available ? 'Model available.' : 'Model not found.';
    updateDictationState();
  } catch (error) { dictationAvailable = false; updateDictationState(); dictationStatus.textContent = `Check failed: ${String(error)}`; }
});
document.querySelector('#save-dictation').addEventListener('click', async () => {
  if (!invoke) return;
  try {
    await invoke('save_dictation_model', { model: dictationModel.value });
    dictationStatus.textContent = 'Model saved. Verify it before dictating.';
    dictationAvailable = false;
    updateDictationState();
  } catch (error) { dictationStatus.textContent = `Save failed: ${String(error)}`; }
});
document.querySelector('#minimize').addEventListener('click', () => invoke?.('minimize_window'));
document.querySelector('#maximize').addEventListener('click', () => invoke?.('toggle_maximize_window'));
document.querySelector('#close').addEventListener('click', () => invoke?.('close_window'));
dragSpace?.addEventListener('mousedown', (event) => {
  if (event.button === 0) invoke?.('start_window_drag');
});
topbar?.addEventListener('mousedown', (event) => {
  if (event.button === 0 && !event.target.closest('button,select,input,label,.window-controls')) {
    invoke?.('start_window_drag');
  }
});
shell?.addEventListener('mousedown', (event) => {
  const top = topbar.getBoundingClientRect();
  const work = workspace.getBoundingClientRect();
  if (event.button === 0 && event.clientY >= top.bottom && event.clientY < work.top && !event.target.closest('button,select,input,label,.window-controls')) {
    invoke?.('start_window_drag');
  }
});
loadSettings();
if (listen) listen('query-progress', ({ payload }) => {
  if (payload.kind === 'chunk') {
    streamedResponse += payload.text;
    response.textContent = streamedResponse;
  } else if (payload.kind === 'status') status.textContent = payload.text;
});
