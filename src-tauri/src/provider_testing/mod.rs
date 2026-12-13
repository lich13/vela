//! Direct provider diagnostics. Only summaries/configuration are persisted;
//! connection prompts are shared globally; credentials and responses stay in this process.
mod bank;
mod compat;
mod connection;
mod downgrade;
mod errors;
mod fingerprint;
mod fingerprint_stream;
mod lm_detector;
mod modeltrace;
mod scheduler;
mod tokenizer;
pub mod types;

use crate::{
    gateway::{testing::Target, ClientId, Gateway},
    storage::{self, AppError, Result},
};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use tokio::sync::{broadcast, watch, Semaphore};
use types::*;

pub const DEFAULT_DETECTION_MODEL: &str = "gpt-6-luna";
pub const DEFAULT_CONNECTION_PROMPT: &str = "Reply with a short greeting.";
const STATE_LIMIT: u64 = 32 * 1024 * 1024;
const MAX_RETAINED_TERMINAL_OUTPUTS: usize = 64;
const MAX_OUTPUTS_BYTES: usize = 8 * 1024 * 1024;
const MAX_RETAINED_RETRY_CONTEXTS: usize = 16;
pub(crate) fn failure(message: &str) -> AppError {
    AppError::new(crate::errors::code::PROVIDER_TEST, message)
}
/// A provider of pi's in Gemini's protocol, whose models no fingerprint bank
/// holds, is tested for its connection alone, as Antigravity's are.
const PI_GEMINI: &str = "Gemini 协议的供应商仅支持连接测试";
use crate::storage::now_ms as now;
fn client_key(client: ClientId) -> &'static str {
    match client {
        ClientId::Codex => "codex",
        ClientId::Claude => "claude",
        ClientId::Agy => "agy",
        ClientId::Grok => "grok",
        ClientId::Dsh => "dsh",
        ClientId::Pi => "pi",
    }
}
fn scope_key(client: ClientId, provider: &str) -> String {
    format!("{}:{provider}", client_key(client))
}
fn config_revision(saved: &Persisted, client: ClientId, provider: &str) -> String {
    let key = scope_key(client, provider);
    storage::digest(
        json!({"detection":saved.detection.get(&key).cloned().unwrap_or_else(|| Detection::for_client(client)),"degraded":saved.degraded.get(&key)})
            .to_string()
            .as_bytes(),
    )
}
fn project_job(job: &Job, contexts: &HashMap<String, Context>) -> Job {
    let mut view = job.clone();
    if view.terminal() {
        view.can_retry = view.can_retry && contexts.contains_key(&view.id);
    }
    view
}
fn retain_terminal_ids<'a>(
    jobs: &'a [Job],
    cap: usize,
    mut eligible: impl FnMut(&'a Job) -> bool,
) -> std::collections::HashSet<&'a str> {
    let candidates: Vec<&'a Job> = jobs
        .iter()
        .rev()
        .filter(|job| job.terminal() && eligible(job))
        .collect();
    let mut kept = std::collections::HashSet::with_capacity(cap.min(candidates.len()));
    if cap == 0 || candidates.is_empty() {
        return kept;
    }
    let mut covered_scopes = std::collections::HashSet::new();
    for job in &candidates {
        if kept.len() >= cap {
            return kept;
        }
        if !job.automatic && covered_scopes.insert((job.client_id, job.provider_id.as_str())) {
            kept.insert(job.id.as_str());
        }
    }
    for job in &candidates {
        if kept.len() >= cap {
            return kept;
        }
        if covered_scopes.insert((job.client_id, job.provider_id.as_str())) {
            kept.insert(job.id.as_str());
        }
    }
    for manual_pass in [true, false] {
        for job in &candidates {
            if kept.len() >= cap {
                return kept;
            }
            if (!job.automatic) == manual_pass {
                kept.insert(job.id.as_str());
            }
        }
    }
    kept
}
/// The bytes a save writes: at most 1000 finished jobs and, should those still
/// outgrow the file's limit, without as many of the oldest finished ones as
/// it takes to fit, rather than a file no later write can replace.
fn encode(next: &mut Persisted) -> Result<Vec<u8>> {
    let mut over = next
        .jobs
        .iter()
        .filter(|job| job.terminal())
        .count()
        .saturating_sub(1000);
    next.jobs.retain(|job| {
        if over > 0 && job.terminal() {
            over -= 1;
            false
        } else {
            true
        }
    });
    loop {
        let bytes = serde_json::to_vec(next).map_err(|_| failure("测试状态无法保存"))?;
        let mut excess = (bytes.len() as u64).saturating_sub(STATE_LIMIT);
        let before = next.jobs.len();
        next.jobs.retain(|job| {
            if excess == 0 || !job.terminal() {
                return true;
            }
            // A job takes its bytes and one comma with it.
            let size = serde_json::to_vec(job).map_or(0, |bytes| bytes.len() as u64 + 1);
            excess = excess.saturating_sub(size);
            false
        });
        if next.jobs.len() == before {
            return Ok(bytes);
        }
    }
}
#[derive(Clone)]
struct Context {
    request: Request,
    target: Target,
    challenges: Vec<(usize, String)>,
    bank: Option<Arc<modeltrace::Bank>>,
    lm: Option<Arc<lm_detector::Resource>>,
    engine: Engine,
    sample_count: usize,
    detection_revision: Option<String>,
}
struct Data {
    directory: PathBuf,
    bank: Option<bank::Resource>,
    modeltrace_metadata: Option<Value>,
    saved: Persisted,
    revision: String,
    outputs: HashMap<String, Output>,
    contexts: HashMap<String, Context>,
    cancel: HashMap<String, watch::Sender<bool>>,
    detection_status: HashMap<String, DetectionStatus>,
    /// When an automatic round that failed to start is tried again, and why
    /// it failed.
    failed_starts: HashMap<String, (i64, String)>,
    frequencies: std::collections::BTreeMap<String, u64>,
    frequency_sampled_at: Option<i64>,
    frequency_error: HashMap<String, String>,
    error: Option<String>,
    bank_updating: bool,
    lm_updating: bool,
    lm_error: Option<String>,
    lm_status: Option<Value>,
}
impl Data {
    pub(super) fn ensure_lm_status(&mut self) -> Value {
        if let Some(status) = &self.lm_status {
            return status.clone();
        }
        let status = lm_detector::initial_status(&self.directory);
        self.lm_status = Some(status.clone());
        status
    }
    pub(super) fn ensure_bank(&mut self) -> &bank::Resource {
        let dir = self.directory.as_path();
        let saved = &self.saved.bank;
        let resource = self
            .bank
            .get_or_insert_with(|| bank::Resource::load_at(Some(dir), saved));
        if self.modeltrace_metadata.is_none() {
            self.modeltrace_metadata = Some(resource.metadata.clone());
        }
        resource
    }
    pub(super) fn ensure_modeltrace_metadata(&mut self) -> Value {
        if let Some(resource) = &self.bank {
            let meta = resource.metadata.clone();
            self.modeltrace_metadata = Some(meta.clone());
            return meta;
        }
        if let Some(meta) = &self.modeltrace_metadata {
            return meta.clone();
        }
        let meta = bank::Resource::metadata_at(Some(self.directory.as_path()), &self.saved.bank);
        self.modeltrace_metadata = Some(meta.clone());
        meta
    }
    pub(super) fn has_active_fingerprint(&self, engine: Option<Engine>) -> bool {
        self.saved.jobs.iter().any(|job| {
            !job.terminal()
                && job.kind == Kind::Fingerprint
                && engine.is_none_or(|wanted| job.engine == wanted)
        })
    }
    fn output_bytes(output: &Output) -> usize {
        output.text.len()
            + output.groups.values().map(String::len).sum::<usize>()
            + output
                .error
                .as_ref()
                .map_or(0, |e| e.message.len() + e.body.len())
            + output
                .group_errors
                .values()
                .map(|e| e.message.len() + e.body.len())
                .sum::<usize>()
    }
    fn prune_outputs_bytes(&mut self) {
        let mut total: usize = self.outputs.values().map(Self::output_bytes).sum();
        if total <= MAX_OUTPUTS_BYTES {
            return;
        }
        for job in &self.saved.jobs {
            if total <= MAX_OUTPUTS_BYTES {
                break;
            }
            if job.terminal() && !self.cancel.contains_key(&job.id) {
                if let Some(removed) = self.outputs.remove(&job.id) {
                    total = total.saturating_sub(Self::output_bytes(&removed));
                }
            }
        }
    }
}
struct Shared {
    path: PathBuf,
    data: Mutex<Data>,
    gateways: Vec<Gateway>,
    events: broadcast::Sender<()>,
    scheduler_wake: tokio::sync::Notify,
    jobs: Arc<Semaphore>,
    lm: Mutex<Option<Arc<lm_detector::Resource>>>,
    #[cfg(test)]
    clock: std::sync::atomic::AtomicI64,
}
#[derive(Clone)]
pub struct Service(Arc<Shared>);
impl Service {
    fn now(&self) -> i64 {
        #[cfg(test)]
        {
            let at = self.0.clock.load(std::sync::atomic::Ordering::SeqCst);
            if at != 0 {
                return at;
            }
        }
        now()
    }
    pub fn new(directory: &Path, gateways: impl Into<Vec<Gateway>>) -> Result<Self> {
        let gateways = gateways.into();
        let path = directory.join("provider-tests.json");
        let raw = storage::read_bounded(&path, STATE_LIMIT)?;
        let (mut saved, mut changed) = match raw.as_deref() {
            Some(bytes) => match serde_json::from_slice::<Persisted>(bytes)
                .ok()
                .filter(|saved| saved.schema == 3)
            {
                Some(saved) => (saved, false),
                None => {
                    let _ = storage::preserve_corrupt(&path, bytes);
                    (Persisted::default(), true)
                }
            },
            None => (Persisted::default(), false),
        };
        for job in &mut saved.jobs {
            if !job.terminal() {
                if job.automatic && job.started_at.is_some() {
                    let timing = saved
                        .detection_timing
                        .entry(scope_key(job.client_id, &job.provider_id))
                        .or_default();
                    timing.anchor_at = Some(now());
                    timing.last_started_at = timing.last_started_at.max(job.started_at);
                }
                job.status = "interrupted".into();
                job.completed_at = Some(now());
                job.error = Some("应用退出时结果未知，未自动重放，请手动重新测试".into());
                changed = true;
            }
            if job.can_retry {
                job.can_retry = false;
                changed = true;
            }
        }
        if let Some(legacy_bank) = saved.bank.data.take() {
            match serde_json::to_vec(&legacy_bank)
                .map_err(|_| failure("指纹缓存格式无效"))
                .and_then(|bytes| bank::write_cache(directory, &bytes))
            {
                Ok(()) => changed = true,
                Err(_) => saved.bank.data = Some(legacy_bank),
            }
        }
        let mut revision = storage::revision(raw.as_deref());
        if changed {
            let bytes = encode(&mut saved)?;
            storage::atomic_write_bounded(&path, &bytes, Some(&revision), STATE_LIMIT)?;
            revision = storage::digest(&bytes);
        }
        let (events, _) = broadcast::channel(32);
        Ok(Self(Arc::new(Shared {
            path,
            gateways,
            events,
            scheduler_wake: tokio::sync::Notify::new(),
            jobs: Arc::new(Semaphore::new(2)),
            lm: Mutex::new(None),
            #[cfg(test)]
            clock: std::sync::atomic::AtomicI64::new(0),
            data: Mutex::new(Data {
                directory: directory.to_path_buf(),
                bank: None,
                modeltrace_metadata: None,
                saved,
                revision,
                outputs: HashMap::new(),
                contexts: HashMap::new(),
                cancel: HashMap::new(),
                detection_status: HashMap::new(),
                failed_starts: HashMap::new(),
                frequencies: Default::default(),
                frequency_sampled_at: None,
                frequency_error: Default::default(),
                error: None,
                bank_updating: false,
                lm_updating: false,
                lm_error: None,
                lm_status: None,
            }),
        })))
    }
    /// The gateway of a client; an error for a client none was handed over for.
    fn gateway(&self, client: ClientId) -> Result<&Gateway> {
        self.0
            .gateways
            .iter()
            .find(|gateway| gateway.client_id() == client)
            .ok_or_else(|| failure("该客户端未接入供应商测试"))
    }
    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.0.events.subscribe()
    }
    fn changed(&self) {
        let _ = self.0.events.send(());
    }
    fn save(&self, data: &mut Data, mut next: Persisted) -> Result<()> {
        let bytes = encode(&mut next)?;
        storage::atomic_write_bounded(&self.0.path, &bytes, Some(&data.revision), STATE_LIMIT)?;
        data.revision = storage::digest(&bytes);
        data.saved = next;
        let mut keep_outputs =
            retain_terminal_ids(&data.saved.jobs, MAX_RETAINED_TERMINAL_OUTPUTS, |job| {
                data.outputs.contains_key(&job.id) && !data.cancel.contains_key(&job.id)
            });
        let mut keep_contexts =
            retain_terminal_ids(&data.saved.jobs, MAX_RETAINED_RETRY_CONTEXTS, |job| {
                job.can_retry
                    && data.contexts.contains_key(&job.id)
                    && !data.cancel.contains_key(&job.id)
            });
        for job in &data.saved.jobs {
            if !job.terminal() || data.cancel.contains_key(&job.id) {
                keep_outputs.insert(job.id.as_str());
                keep_contexts.insert(job.id.as_str());
            }
        }
        data.outputs
            .retain(|id, _| keep_outputs.contains(id.as_str()));
        data.contexts
            .retain(|id, _| keep_contexts.contains(id.as_str()));
        data.prune_outputs_bytes();
        Ok(())
    }
    pub fn state(&self, client: ClientId, provider: &str) -> Result<State> {
        self.gateway(client)?.test_endpoint(provider, None)?;
        let mut data = self.0.data.lock();
        let updating = data.bank_updating;
        let checked_at = data.saved.bank.checked_at;
        let error = data.saved.bank.error.clone();
        let meta = data.ensure_modeltrace_metadata();
        let model_trace_status =
            bank::Resource::format_status(&meta, checked_at, error.as_deref(), updating);
        let lm_detector_status = lm_detector::status(&mut data);
        let scope = |job: &&Job| job.client_id == client && job.provider_id == provider;
        let key = scope_key(client, provider);
        let detection = data
            .saved
            .detection
            .get(&key)
            .cloned()
            .unwrap_or_else(|| Detection::for_client(client));
        let mut detection_status: Vec<DetectionStatus> = data
            .detection_status
            .get(&key)
            .cloned()
            .into_iter()
            .collect();
        if detection_status.is_empty() && !detection.enabled {
            detection_status.push(DetectionStatus {
                provider_id: provider.to_owned(),
                status: "disabled".into(),
                model: detection.model.clone(),
                recent_requests: None,
                last_started_at: data
                    .saved
                    .detection_timing
                    .get(&key)
                    .and_then(|t| t.last_started_at),
                interval_minutes: None,
                next_at: None,
                cooldown_until: None,
                error: None,
            });
        }
        Ok(State {
            revision: config_revision(&data.saved, client, provider),
            connection_prompt: data.saved.connection_prompt.clone(),
            platform: data
                .saved
                .platforms
                .get(client_key(client))
                .cloned()
                .unwrap_or_else(|| PlatformSettings::for_client(client)),
            banks: json!({"modelTrace":model_trace_status,"lmDetector":lm_detector_status}),
            jobs: data
                .saved
                .jobs
                .iter()
                .rev()
                .filter(scope)
                .map(|job| project_job(job, &data.contexts))
                .collect(),
            last_models: data
                .saved
                .last_models
                .get(&key)
                .cloned()
                .unwrap_or_default(),
            detection,
            degraded: data
                .saved
                .degraded
                .iter()
                .filter(|(id, _)| id.as_str() == key)
                .map(|(_, value)| (provider.to_owned(), value.clone()))
                .collect(),
            detection_status,
            error: data.error.clone(),
        })
    }
    pub fn detail(&self, id: &str) -> Result<Detail> {
        let data = self.0.data.lock();
        let job = data
            .saved
            .jobs
            .iter()
            .find(|j| j.id == id)
            .map(|job| project_job(job, &data.contexts))
            .ok_or_else(|| failure("测试记录已不存在"))?;
        Ok(Detail {
            job,
            output: data.outputs.get(id).cloned(),
        })
    }
    fn validate(&self, request: &Request) -> Result<()> {
        if request.model.trim().is_empty()
            || request.model.len() > 256
            || request.model.chars().any(char::is_control)
            || !(1..=3).contains(&request.concurrency)
        {
            return Err(failure("请选择有效模型和 1–3 并发"));
        }
        if !connection::text_model(&request.model) {
            return Err(failure("请选择普通对话模型"));
        }
        Ok(())
    }
    pub fn start(&self, request: Request) -> Result<Job> {
        // The fingerprint banks hold no Gemini model.
        if request.client_id == ClientId::Agy && request.kind == Kind::Fingerprint {
            return Err(failure("Antigravity 支持连接测试"));
        }
        if request.kind == Kind::Fingerprint
            && self
                .gateway(request.client_id)?
                .pi_gemini_provider(&request.provider_id)
        {
            return Err(failure(PI_GEMINI));
        }
        self.start_job(request, false)
    }
    pub fn set_prompt(&self, prompt: String) -> Result<()> {
        if prompt.trim().is_empty() {
            return Err(failure("请输入测试文案"));
        }
        if prompt.len() > 256 * 1024 {
            return Err(failure("测试文案过长"));
        }
        let mut data = self.0.data.lock();
        if data.saved.connection_prompt == prompt {
            return Ok(());
        }
        let mut next = data.saved.clone();
        next.connection_prompt = prompt;
        self.save(&mut data, next)?;
        drop(data);
        self.changed();
        Ok(())
    }
    pub fn set_platform(&self, client: ClientId, mut settings: PlatformSettings) -> Result<()> {
        if ![1, 3].contains(&settings.model_trace_samples)
            || ![1, 3].contains(&settings.lm_detector_samples)
        {
            return Err(failure("采样组数只能是 1 或 3"));
        }
        settings.degraded_model_id = settings.degraded_model_id.trim().to_owned();
        if !scheduler::valid_model(&settings.degraded_model_id)
            || !connection::text_model(&settings.degraded_model_id)
        {
            return Err(failure("请输入有效的降智目标模型"));
        }
        let mut data = self.0.data.lock();
        let mut next = data.saved.clone();
        next.platforms.insert(client_key(client).into(), settings);
        self.save(&mut data, next)?;
        drop(data);
        self.changed();
        Ok(())
    }
    fn cleanup_idle_resources(&self) {
        // Lock order: self.0.lm -> self.0.data (same as lm_resource_for).
        let mut lm = self.0.lm.lock();
        let mut data = self.0.data.lock();
        if !data.bank_updating && !data.has_active_fingerprint(Some(Engine::ModelTrace)) {
            data.bank = None;
        }
        if !data.lm_updating && !data.has_active_fingerprint(Some(Engine::LmDetector)) {
            *lm = None;
        }
    }
    fn start_job(&self, request: Request, automatic: bool) -> Result<Job> {
        let outcome = self.start_job_inner(request, automatic);
        if outcome.is_err() {
            self.cleanup_idle_resources();
        }
        outcome
    }
    fn start_job_inner(&self, mut request: Request, automatic: bool) -> Result<Job> {
        let target = self.gateway(request.client_id)?.test_target_at(
            &request.provider_id,
            Some(&request.expected_revision),
            request.endpoint.as_deref(),
        )?;
        request.endpoint = Some(target.base_url.clone());
        // A provider of pi's may have turned to Gemini's protocol since its
        // detection was set.
        if request.kind == Kind::Fingerprint && request.client_id == ClientId::Pi && target.gemini()
        {
            return Err(failure(PI_GEMINI));
        }
        // Remembered as picked, before the default choice resolves to a model.
        let selected = request.model.clone();
        if request.kind == Kind::Connection && request.model.is_empty() {
            request.model = self.default_connection_model(&target);
        }
        self.validate(&request)?;
        if request.kind == Kind::Fingerprint {
            self.check_cached_model(&target, &request.model)?;
        }
        let platform = self
            .0
            .data
            .lock()
            .saved
            .platforms
            .get(client_key(request.client_id))
            .cloned()
            .unwrap_or_else(|| PlatformSettings::for_client(request.client_id));
        let lm = if request.kind == Kind::Fingerprint && platform.engine == Engine::LmDetector {
            Some(self.lm_resource_for(request.tokenizer)?)
        } else {
            None
        };
        request.concurrency = request.concurrency.min(platform.samples());
        if request.tokenizer
            && (automatic
                || request.kind != Kind::Fingerprint
                || platform.engine != Engine::LmDetector)
        {
            return Err(failure("分词器仅用于 LM Detector 手动检测"));
        }
        let mut data = self.0.data.lock();
        if data.saved.jobs.iter().any(|j| {
            !j.terminal()
                && j.client_id == request.client_id
                && j.provider_id == request.provider_id
        }) {
            return Err(failure("该供应商已有测试正在运行或排队"));
        }
        if request.kind == Kind::Connection {
            let prompt = request
                .prompt
                .get_or_insert_with(|| data.saved.connection_prompt.clone());
            if prompt.trim().is_empty() {
                return Err(failure("请输入测试文案"));
            }
        } else {
            request.prompt = None;
        }
        let snapshot = if request.kind == Kind::Fingerprint && platform.engine == Engine::ModelTrace
        {
            Some(data.ensure_bank().snapshot.clone()?)
        } else {
            None
        };
        if request.kind == Kind::Fingerprint && platform.verdict_mode == VerdictMode::Relaxed {
            let recognized = match platform.engine {
                Engine::LmDetector => lm.as_ref().is_some_and(|lm| {
                    downgrade::lm_contains(&lm.detector, &platform.degraded_model_id)
                }),
                Engine::ModelTrace => snapshot.as_ref().is_some_and(|snapshot| {
                    downgrade::modeltrace_contains(snapshot, &platform.degraded_model_id)
                }),
            };
            if !recognized {
                return Err(failure("当前检测库无法识别指定的降智模型"));
            }
        }
        let challenges = if request.kind == Kind::Fingerprint {
            if platform.engine == Engine::LmDetector {
                lmfpd::generate_challenges(platform.samples())
                    .map_err(|_| failure("指纹挑战生成失败"))?
                    .into_iter()
                    .map(|c| (c.expected_count as usize, c.prompt))
                    .collect()
            } else {
                modeltrace::challenges()
                    .into_iter()
                    .take(platform.samples())
                    .collect()
            }
        } else {
            vec![]
        };
        let job = Job {
            id: uuid::Uuid::new_v4().to_string(),
            client_id: request.client_id,
            provider_id: target.provider_id.clone(),
            provider_name: target.provider_name.clone(),
            provider_version: target.version.clone(),
            endpoint: Some(target.base_url.clone()),
            kind: request.kind,
            mode: Mode::Text,
            requested_model: request.model.clone(),
            forwarded_model: target.model(&request.model),
            returned_model: None,
            status: "queued".into(),
            created_at: self.now(),
            started_at: None,
            completed_at: None,
            elapsed_ms: 0,
            first_byte_ms: None,
            error: None,
            report: None,
            groups: challenges
                .iter()
                .enumerate()
                .map(|(index, (expected, _))| Group {
                    index,
                    expected: *expected,
                    status: "pending".into(),
                    ..Default::default()
                })
                .collect(),
            automatic,
            can_retry: false,
            completion_reason: None,
            engine: platform.engine,
            sample_count: if request.kind == Kind::Fingerprint {
                platform.samples()
            } else {
                1
            },
            resource_version: lm
                .as_ref()
                .map(|r| r.version())
                .or_else(|| snapshot.as_ref().map(|r| r.version.clone()))
                .unwrap_or(Value::Null),
            tokenizer: request.tokenizer,
            tokenizer_result: None,
            verdict_mode: platform.verdict_mode,
            degraded_model_id: platform.degraded_model_id.clone(),
        };
        let mut next = data.saved.clone();
        next.jobs.push(job.clone());
        if !automatic {
            let last = next
                .last_models
                .entry(scope_key(job.client_id, &job.provider_id))
                .or_default();
            match job.kind {
                Kind::Connection => last.connection = selected,
                Kind::Fingerprint => last.fingerprint = selected,
            }
        }
        self.save(&mut data, next)?;
        let (cancel, receiver) = watch::channel(false);
        data.cancel.insert(job.id.clone(), cancel);
        data.outputs.insert(job.id.clone(), Output::default());
        let detection_revision =
            automatic.then(|| config_revision(&data.saved, job.client_id, &job.provider_id));
        data.contexts.insert(
            job.id.clone(),
            Context {
                request,
                target,
                challenges,
                bank: snapshot,
                lm,
                engine: platform.engine,
                sample_count: platform.samples(),
                detection_revision,
            },
        );
        drop(data);
        self.launch(job.id.clone(), receiver);
        if !automatic {
            self.changed();
        }
        Ok(job)
    }
    fn launch(&self, id: String, mut cancel: watch::Receiver<bool>) {
        let service = self.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            let work = async {
                let _permit = service
                    .0
                    .jobs
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|_| failure("测试调度已停止"))?;
                let context = service
                    .0
                    .data
                    .lock()
                    .contexts
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| failure("测试上下文已失效"))?;
                let gateway = service.gateway(context.target.client_id)?;
                gateway
                    .verify_test_version(&context.target.provider_id, &context.target.version)?;
                gateway
                    .test_endpoint(&context.target.provider_id, Some(&context.target.base_url))?;
                let prep_svc = service.clone();
                let prep_id = id.clone();
                let prep_ctx = context.clone();
                tokio::task::spawn_blocking(move || {
                    if prep_svc.detail(&prep_id)?.job.automatic {
                        prep_svc.prepare_automatic(&prep_id, &prep_ctx)
                    } else {
                        prep_svc.update(&prep_id, |job, _| {
                            job.status = "running".into();
                            job.started_at = Some(prep_svc.now());
                        })
                    }
                })
                .await
                .map_err(|_| failure("测试任务初始化中断"))??;
                if context.request.kind == Kind::Fingerprint {
                    service.run_fingerprint(&id, &context).await
                } else {
                    service.run_connection(&id, &context).await
                }
            };
            let outcome = tokio::select! { biased;
                _ = async { if !*cancel.borrow() { let _ = cancel.changed().await; } } => Err(failure("测试已停止，已派发请求的上游处理可能仍在继续")),
                result = work => result,
            };
            let cancelled = *cancel.borrow();
            let elapsed = started.elapsed().as_millis() as u64;
            let finish_svc = service.clone();
            let finish_id = id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                finish_svc.finish(&finish_id, outcome, cancelled, elapsed);
            })
            .await;
        });
    }
    fn update(&self, id: &str, change: impl FnOnce(&mut Job, &mut Output)) -> Result<()> {
        let mut data = self.0.data.lock();
        let mut next = data.saved.clone();
        let job = next
            .jobs
            .iter_mut()
            .find(|j| j.id == id)
            .ok_or_else(|| failure("测试记录不存在"))?;
        let output = data.outputs.entry(id.into()).or_default();
        change(job, output);
        self.save(&mut data, next)?;
        drop(data);
        self.changed();
        Ok(())
    }
    fn progress(&self, id: &str, change: impl FnOnce(&mut Job, &mut Output)) {
        let mut data = self.0.data.lock();
        {
            let Data { saved, outputs, .. } = &mut *data;
            if let Some(job) = saved.jobs.iter_mut().find(|j| j.id == id) {
                change(job, outputs.entry(id.into()).or_default());
            }
        }
        data.prune_outputs_bytes();
        drop(data);
        self.changed();
    }
    pub(super) fn progress_checked(
        &self,
        id: &str,
        change: impl FnOnce(&mut Job, &mut Output),
    ) -> Result<()> {
        let mut data = self.0.data.lock();
        {
            let Data { saved, outputs, .. } = &mut *data;
            let job = saved
                .jobs
                .iter_mut()
                .find(|j| j.id == id)
                .ok_or_else(|| failure("测试记录不存在"))?;
            change(job, outputs.entry(id.into()).or_default());
        }
        data.prune_outputs_bytes();
        drop(data);
        self.changed();
        Ok(())
    }
    fn finish(&self, id: &str, result: Result<()>, cancelled: bool, elapsed: u64) {
        let automatic = self.detail(id).is_ok_and(|d| d.job.automatic);
        if automatic && !cancelled && result.is_ok() {
            self.apply_degradation(id);
        }
        let mut data = self.0.data.lock();
        let detection_revision = data
            .contexts
            .get(id)
            .and_then(|c| c.detection_revision.clone());
        data.outputs.entry(id.into()).or_default();
        let mut next = data.saved.clone();
        let saved = match next.jobs.iter_mut().find(|j| j.id == id) {
            Some(job) => {
                job.status = if cancelled {
                    "cancelled"
                } else if result.is_ok() {
                    "completed"
                } else {
                    "failed"
                }
                .into();
                job.error = result.err().map(|e| e.message);
                job.completed_at = Some(self.now());
                job.elapsed_ms = elapsed;
                for group in &mut job.groups {
                    if matches!(group.status.as_str(), "running" | "pending") {
                        group.status = "cancelled".into();
                        group.retryable = false;
                        group.uncertain = group.attempts > 0;
                    }
                }
                if cancelled {
                    if let Some(tokenizer) = job
                        .tokenizer_result
                        .as_mut()
                        .filter(|r| r["status"] == "running")
                    {
                        tokenizer["status"] = "cancelled".into();
                    }
                }
                job.can_retry = !cancelled
                    && !job.automatic
                    && job
                        .groups
                        .iter()
                        .any(|g| g.status == "failed" && g.retryable && !g.uncertain);
                // A round of detection that ran under the current settings is
                // where the next one is counted from.
                if job.automatic
                    && job.started_at.is_some()
                    && detection_revision.as_deref()
                        == Some(
                            config_revision(&data.saved, job.client_id, &job.provider_id).as_str(),
                        )
                {
                    next.detection_timing
                        .entry(scope_key(job.client_id, &job.provider_id))
                        .or_default()
                        .anchor_at = job.completed_at;
                }
                self.save(&mut data, next)
            }
            None => Err(failure("测试记录不存在")),
        };
        drop(data);
        // Resources go before the job is seen to have finished.
        self.cleanup_idle_resources();
        let mut data = self.0.data.lock();
        data.cancel.remove(id);
        if let Err(error) = saved {
            data.error = Some(error.message);
        }
        if data
            .saved
            .jobs
            .iter()
            .any(|job| job.id == id && job.terminal() && !job.can_retry)
        {
            data.contexts.remove(id);
        } else if let Some(ctx) = data.contexts.get_mut(id) {
            ctx.bank = None;
            ctx.lm = None;
        }
        drop(data);
        self.changed();
    }
    pub fn cancel(&self, id: &str) -> Result<()> {
        let data = self.0.data.lock();
        if let Some(cancel) = data.cancel.get(id) {
            cancel.send_replace(true);
            return Ok(());
        }
        if data.saved.jobs.iter().any(|j| j.id == id) {
            Ok(())
        } else {
            Err(failure("测试记录不存在"))
        }
    }
    pub fn retry(&self, id: &str) -> Result<Job> {
        let outcome = self.retry_inner(id);
        if outcome.is_err() {
            self.cleanup_idle_resources();
        }
        outcome
    }
    fn retry_inner(&self, id: &str) -> Result<Job> {
        let (base_context, wanted_version) = {
            let data = self.0.data.lock();
            let ctx = data
                .contexts
                .get(id)
                .cloned()
                .ok_or_else(|| failure("原测试上下文已失效，请重新测试"))?;
            self.gateway(ctx.target.client_id)?
                .verify_test_version(&ctx.target.provider_id, &ctx.target.version)?;
            if data.saved.jobs.iter().any(|j| {
                j.id != id
                    && !j.terminal()
                    && j.client_id == ctx.target.client_id
                    && j.provider_id == ctx.target.provider_id
            }) {
                return Err(failure("该供应商已有测试正在运行"));
            }
            let wanted = data
                .saved
                .jobs
                .iter()
                .find(|j| j.id == id && j.can_retry && j.terminal())
                .map(|j| j.resource_version.clone())
                .ok_or_else(|| failure("没有可安全重试的失败组"))?;
            (ctx, wanted)
        };
        let reloaded_lm = if base_context.request.kind == Kind::Fingerprint
            && base_context.engine == Engine::LmDetector
            && base_context.lm.is_none()
        {
            let need_tok = base_context.request.tokenizer;
            let mut lm = self.lm_resource_for(need_tok)?;
            if lm.version() != wanted_version {
                if let Ok(builtin) = Self::lm_builtin_resource_for(need_tok) {
                    if builtin.version() == wanted_version {
                        lm = builtin;
                    }
                }
            }
            if lm.version() != wanted_version {
                return Err(failure("原测试所用指纹库已更新，请重新测试"));
            }
            Some(lm)
        } else {
            None
        };
        let mut data = self.0.data.lock();
        let mut context = data
            .contexts
            .get(id)
            .cloned()
            .ok_or_else(|| failure("原测试上下文已失效，请重新测试"))?;
        self.gateway(context.target.client_id)?
            .verify_test_version(&context.target.provider_id, &context.target.version)?;
        if data.saved.jobs.iter().any(|j| {
            j.id != id
                && !j.terminal()
                && j.client_id == context.target.client_id
                && j.provider_id == context.target.provider_id
        }) {
            return Err(failure("该供应商已有测试正在运行"));
        }
        if context.request.kind == Kind::Fingerprint {
            match context.engine {
                Engine::LmDetector => {
                    if context.lm.is_none() {
                        context.lm = reloaded_lm;
                    }
                }
                Engine::ModelTrace => {
                    if context.bank.is_none() {
                        let mut bank = data.ensure_bank().snapshot.clone()?;
                        if bank.version != wanted_version {
                            if let Ok(bundled) = modeltrace::bundled_bank() {
                                if bundled.version == wanted_version {
                                    bank = Arc::new(bundled);
                                }
                            }
                        }
                        if bank.version != wanted_version {
                            return Err(failure("原测试所用指纹库已更新，请重新测试"));
                        }
                        context.bank = Some(bank);
                    }
                }
            }
            data.contexts.insert(id.into(), context.clone());
        }
        let mut next = data.saved.clone();
        let job = next
            .jobs
            .iter_mut()
            .find(|j| j.id == id && j.can_retry && j.terminal())
            .ok_or_else(|| failure("没有可安全重试的失败组"))?;
        for group in &mut job.groups {
            if group.retryable && !group.uncertain && group.status == "failed" {
                group.status = "pending".into();
                group.error = None;
            }
        }
        job.status = "queued".into();
        job.completed_at = None;
        job.error = None;
        job.can_retry = false;
        let result = job.clone();
        self.save(&mut data, next)?;
        let (sender, receiver) = watch::channel(false);
        data.cancel.insert(id.into(), sender);
        drop(data);
        self.launch(id.into(), receiver);
        self.changed();
        Ok(result)
    }
    pub async fn update_bank(&self) -> Result<Value> {
        {
            let mut data = self.0.data.lock();
            if data.bank_updating {
                return Err(failure("指纹库正在更新"));
            }
            if data
                .saved
                .bank
                .checked_at
                .is_some_and(|at| now() - at < 60_000)
            {
                return Err(failure("请稍后再更新指纹库"));
            }
            data.bank_updating = true;
        }
        self.changed();
        let dir = self.0.path.parent().unwrap().to_path_buf();
        let result = tokio::time::timeout(std::time::Duration::from_secs(90), bank::update())
            .await
            .unwrap_or_else(|_| Err(failure("指纹库更新超时，已保留当前版本")))
            .and_then(|(saved, raw, resource)| {
                bank::write_cache(&dir, &raw)?;
                Ok((saved, resource))
            });
        let commit_svc = self.clone();
        let saved = tokio::task::spawn_blocking(move || {
            let mut data = commit_svc.0.data.lock();
            data.bank_updating = false;
            let mut next = data.saved.clone();
            let mut loaded_resource = None;
            match result {
                Ok((mut bank, resource)) => {
                    bank.data = None;
                    next.bank = bank;
                    loaded_resource = Some(resource);
                }
                Err(error) => {
                    next.bank.error = Some(error.message);
                    next.bank.checked_at = Some(now());
                }
            }
            commit_svc.save(&mut data, next)?;
            if let Some(resource) = loaded_resource {
                data.modeltrace_metadata = Some(resource.metadata.clone());
                if data.has_active_fingerprint(Some(Engine::ModelTrace)) {
                    data.bank = Some(resource);
                } else {
                    data.bank = None;
                }
            }
            let checked_at = data.saved.bank.checked_at;
            let error = data.saved.bank.error.clone();
            let meta = data.ensure_modeltrace_metadata();
            Ok(bank::Resource::format_status(
                &meta,
                checked_at,
                error.as_deref(),
                false,
            ))
        })
        .await
        .map_err(|_| failure("指纹库更新状态保存中断"))??;
        self.changed();
        Ok(saved)
    }
}
#[cfg(test)]
#[path = "pi_gemini_tests.rs"]
mod pi_gemini_tests;
#[cfg(test)]
mod tests;
