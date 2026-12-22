//! The streaming translator: provider protocols, retry ladder and fallback.
//!
//! Port of `Translator` in `windows/deepl_ofm/services/translation.py`.
//!
//! The pipeline for one job is:
//!
//! 1. [`TextChunker::split`] turns the document into one chunk per line.
//! 2. Each chunk is translated with the prompt ladder from [`PromptPlan`]:
//!    structurally recognised headings get the heading instruction, other
//!    blocks the styled instruction plus its fallbacks, and TranslateGemma the
//!    instruction published by its model card.
//! 3. Every candidate is validated with [`OutputSanitizer`], the protected
//!    tokens are restored and the source line's trailing punctuation is kept.
//! 4. A block that never validates is left in the source language and counted
//!    as a warning; when every block failed the whole job is retried on the
//!    fallback configuration.
//!
//! The [`Translator`] holds only the HTTP client, so several tasks may share
//! one instance (the app runs translate, file and write jobs concurrently).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use reqwest::{Client, ClientBuilder};

use ofm_config::{BackendConfig, BackendKind, PromptFamily};
use ofm_i18n::Language;
use ofm_text::{
    text_weight, OutputSanitizer, PromptBuilder, TextChunk, TextChunker, TokenRestorer,
    TranslationStyle, TranslationTone,
};

use crate::budget::OutputBudget;
use crate::error::{http_error, ErrorKind, TranslationError};
use crate::pipeline::{
    contains_markdown, markdown_structure, plan_blocks, preserves_table_row, rewrap,
    split_mixed_line, translation_chunks, validated, validated_lines, with_source_language, Block,
    Candidate, CandidateSelector,
};
use crate::probe::probe_models;
use crate::prompt::{unique_prompts, whole_text_prompt, PromptPlan};
use crate::request::{CancelFlag, PartialFn, TranslateRequest, TranslationOutput};
use crate::wire::{
    chat_endpoint, consume_ollama, consume_openai, json_headers, ollama_body, ollama_warm_up_body,
    openai_body, openai_trailer, openai_warm_up_body, GenerationStats, Protocol,
};

/// Connect timeout, like `_CONNECT_TIMEOUT` in the Python module.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Read timeout: the Python translator timeout (180 s).
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(180);
/// How often the cancel flag is polled while waiting for network data.
const CANCEL_POLL: Duration = Duration::from_millis(40);
/// Pause before a lowered-temperature retry (Python: 0.120 s).
const RETRY_DELAY: Duration = Duration::from_millis(120);
/// How often a request that failed on the way is sent again.
const TRANSIENT_RETRIES: u32 = 2;
/// Longest wait for a busy provider.
const MAX_PATIENCE: Duration = Duration::from_secs(30);
/// Longest wait when a fallback provider is ready to take over.
const FALLBACK_PATIENCE: Duration = Duration::from_secs(3);
/// Blocks sent at the same time to a provider in the network.
const REMOTE_PARALLELISM: usize = 3;
/// Failed attempts to translate lines together before a job stops trying.
const GROUP_FAILURES: usize = 2;
/// Coalesce the streamed preview before copying the accumulated text.
const PREVIEW_INTERVAL: Duration = Duration::from_millis(120);
/// Largest streamed line accepted before the response is declared broken.
const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;
/// Byte cap for one `rewrite` response.
const REWRITE_MAX_BYTES: usize = 128_000 * 4;
/// The prompt used to load a model into memory.
const WARM_UP_PROMPT: &str = "Hello";

/// Streaming translation engine for Ollama and OpenAI-compatible backends.
///
/// The type is `Send + Sync` and keeps no per-request state: every job owns its
/// own accumulators, so one translator can serve several tasks at once.
pub struct Translator {
    client: Client,
    /// For servers on this computer or network: a proxy may not reach them.
    direct: Client,
}

impl Default for Translator {
    fn default() -> Self {
        Self::new()
    }
}

impl Translator {
    /// Build a translator (connect timeout 10 s, read timeout 180 s).
    pub fn new() -> Self {
        let build = |builder: ClientBuilder| {
            builder
                .connect_timeout(CONNECT_TIMEOUT)
                .read_timeout(DEFAULT_TIMEOUT)
                .build()
                .unwrap_or_else(|error| {
                    log::warn!("could not build the HTTP client ({error}); using defaults");
                    Client::new()
                })
        };
        Self {
            client: build(Client::builder()),
            direct: build(Client::builder().no_proxy()),
        }
    }

    /// The HTTP client for `config`'s server.
    fn client(&self, config: &BackendConfig) -> &Client {
        if config.is_local_endpoint() {
            &self.direct
        } else {
            &self.client
        }
    }

    // ------------------------------------------------------------------ public

    /// Translate `request.text` line by line, retrying the whole job on the
    /// fallback configuration when the primary backend fails.
    ///
    /// Cancellation is reported as [`ErrorKind::Cancelled`] and never retried.
    pub async fn translate(
        &self,
        request: TranslateRequest<'_>,
    ) -> Result<TranslationOutput, TranslationError> {
        self.translate_text(request, false).await
    }

    /// Translate text in a single request when enabled and the input fits.
    /// Fall back to block translation when the entire reply cannot be used.
    pub async fn translate_text(
        &self,
        request: TranslateRequest<'_>,
        one_request: bool,
    ) -> Result<TranslationOutput, TranslationError> {
        let started = Instant::now();
        check_cancelled(request.cancel.as_ref())?;
        if request.text.trim().is_empty() {
            return Ok(TranslationOutput {
                text: request.text.to_string(),
                duration_ms: Some(0),
                unchanged: true,
                ..TranslationOutput::default()
            });
        }

        let fallback = distinct_fallback(&request);
        let patience = if fallback.is_some() {
            FALLBACK_PATIENCE
        } else {
            MAX_PATIENCE
        };
        let shown = Preview::default();
        let mut failure = match self
            .run_job(
                &shown.watch(&request, None),
                request.config,
                one_request,
                patience,
            )
            .await
        {
            Ok(job) => return Ok(job.into_output(started, false, None)),
            Err(failure) => failure,
        };
        check_cancelled(request.cancel.as_ref())?;
        failure.keep_preview(&shown);
        let Some(fallback) = fallback else {
            return failure.into_result(started, false);
        };

        log::info!(
            "primary translation failed ({}); retrying on the fallback backend",
            failure.error
        );
        // What the primary finished stays on screen until there is more to show.
        let finished = failure.partial.finished.as_str();
        let shown = Preview::default();
        match self
            .run_job(
                &shown.watch(&request, Some(finished)),
                fallback,
                one_request,
                MAX_PATIENCE,
            )
            .await
        {
            Ok(job) => Ok(job.into_output(started, true, None)),
            Err(mut second) => {
                check_cancelled(request.cancel.as_ref())?;
                log::warn!("fallback failed as well ({})", second.error);
                second.keep_preview(&shown);
                // Show the work of whichever backend got further. The reason is
                // the one that stopped that backend.
                if is_longer(&second.partial.finished, finished) {
                    return second.into_result(started, true);
                }
                failure.into_result(started, false)
            }
        }
    }

    /// Improve `text` (DeepL Write) with the editor instruction.
    ///
    /// The text is sent as one block; no line splitting and no token
    /// protection is applied, exactly like the Python `rewrite`. A caller that
    /// needs progress and partial output uses [`Self::rewrite_with`].
    pub async fn rewrite(
        &self,
        text: &str,
        target: &Language,
        config: &BackendConfig,
        fallback: Option<&BackendConfig>,
        cancel: Option<CancelFlag>,
    ) -> Result<TranslationOutput, TranslationError> {
        self.rewrite_with(text, target, config, fallback, cancel, None, None)
            .await
    }

    /// [`Self::rewrite`] with the progress and partial-result callbacks of the
    /// Python `rewrite`.
    ///
    /// Progress reports `(0, 1)` before the stream and `(1, 1)` once the
    /// cleaned text is available; a fallback retry reports `(0, 1)` again and
    /// emits an empty partial first, like the reference implementation.
    #[allow(clippy::too_many_arguments)]
    pub async fn rewrite_with(
        &self,
        text: &str,
        target: &Language,
        config: &BackendConfig,
        fallback: Option<&BackendConfig>,
        cancel: Option<CancelFlag>,
        on_progress: Option<crate::request::ProgressFn>,
        on_partial: Option<crate::request::PartialFn>,
    ) -> Result<TranslationOutput, TranslationError> {
        let started = Instant::now();
        check_cancelled(cancel.as_ref())?;
        let prompt = rewrite_prompt(text, target.english_name);

        let primary = self
            .rewrite_once(&prompt, config, cancel.as_ref(), &on_progress)
            .await;
        let (result, used_fallback) = match primary {
            Ok(result) => (result, false),
            Err(error) => {
                if error.kind == ErrorKind::Cancelled || is_cancelled(cancel.as_ref()) {
                    return Err(TranslationError::new(ErrorKind::Cancelled));
                }
                let fallback = fallback.filter(|candidate| !same_endpoint(candidate, config));
                let Some(fallback) = fallback else {
                    return Err(error);
                };
                log::info!("primary rewrite failed ({error}); retrying on the fallback backend");
                emit_partial(&on_partial, "");
                (
                    self.rewrite_once(&prompt, fallback, cancel.as_ref(), &on_progress)
                        .await?,
                    true,
                )
            }
        };
        emit_partial(&on_partial, &result.text);

        Ok(TranslationOutput {
            text: result.text,
            tokens_per_second: rate(result.stats),
            duration_ms: Some(elapsed_ms(started)),
            used_fallback,
            ..TranslationOutput::default()
        })
    }

    /// Return the model ids advertised by `config`'s backend.
    pub async fn list_models(
        &self,
        config: &BackendConfig,
    ) -> Result<Vec<String>, TranslationError> {
        probe_models(self.client(config), config).await
    }

    /// Load `config`'s model into memory; a 200 response means it is warm.
    pub async fn warm_up(&self, config: &BackendConfig) -> bool {
        if config.model.trim().is_empty() {
            return false;
        }
        let base = config.compatible_base();
        let (url, kind) = match config.kind {
            BackendKind::Ollama => (
                crate::wire::ollama_chat_endpoint(&base),
                BackendKind::Ollama,
            ),
            BackendKind::OpenAI => (
                crate::wire::openai_endpoint(&base, "chat/completions"),
                BackendKind::OpenAI,
            ),
        };
        if validate_url(&url, &base).is_err() {
            return false;
        }
        let Ok(headers) = json_headers(config, &base) else {
            return false;
        };
        let request = match kind {
            BackendKind::Ollama => self
                .client(config)
                .post(&url)
                .headers(headers)
                .json(&ollama_warm_up_body(WARM_UP_PROMPT, config)),
            BackendKind::OpenAI => self
                .client(config)
                .post(&url)
                .headers(headers)
                .json(&openai_warm_up_body(WARM_UP_PROMPT, config)),
        };
        match request.send().await {
            Ok(response) => response.status().as_u16() == 200,
            Err(error) => {
                log::debug!("warm-up request failed: {error}");
                false
            }
        }
    }

    // --------------------------------------------------------------- pipeline

    /// Translate every block and recompose the document.
    ///
    /// `patience` is the longest wait for a provider that asks to come back
    /// later. A job without a single translated block is a failure.
    async fn run_job(
        &self,
        request: &TranslateRequest<'_>,
        config: &BackendConfig,
        one_request: bool,
        patience: Duration,
    ) -> Result<JobResult, JobFailure> {
        let normalized = TextChunker::normalize(request.text);
        let mut rejected_whole_prompt = None;
        let mut known = HashMap::new();
        let mut stats = Some((0, 0.0));
        if one_request {
            if let Some((prompt, output_limit)) = self.whole_prompt(&normalized, request, config) {
                report(&request.on_progress, 0, 1);
                let whole = WholeRequest {
                    output_limit,
                    on_partial: request.on_partial.as_ref(),
                };
                match self
                    .translate_whole(&prompt, &normalized, request, config, whole, patience)
                    .await
                {
                    Ok(Some(reply)) => {
                        check_cancelled(request.cancel.as_ref()).map_err(JobFailure::empty)?;
                        let clean: Vec<&str> =
                            reply.lines.iter().filter_map(Candidate::accepted).collect();
                        if clean.len() == reply.lines.len() {
                            let text = clean.join("\n");
                            emit_partial(&request.on_partial, &text);
                            report(&request.on_progress, 1, 1);
                            return Ok(JobResult {
                                text,
                                stats: reply.stats,
                                ..JobResult::default()
                            });
                        }
                        // Only the doubtful lines are asked for again.
                        known = TextChunker::lines_with_code(normalized.trim_matches('\n'))
                            .map(|(line, _)| line.to_string())
                            .zip(reply.lines)
                            .collect();
                        stats = reply.stats;
                    }
                    Ok(None) => {}
                    Err(error) => return Err(JobFailure::empty(error)),
                }
                emit_partial(&request.on_partial, "");
                rejected_whole_prompt = Some(prompt);
            }
        }
        let (chunks, table_chunks) = translation_chunks(&normalized);
        if chunks.is_empty() {
            return Ok(JobResult {
                text: request.text.to_string(),
                unchanged: true,
                ..JobResult::default()
            });
        }

        let job = BlockJob {
            request,
            config,
            chunks: &chunks,
            table_chunks: &table_chunks,
            rejected_whole_prompt: rejected_whole_prompt.as_deref(),
            known,
            group_failures: AtomicUsize::new(0),
            patience,
        };
        let blocks = plan_blocks(&chunks, &table_chunks);
        let total = chunks.len();
        report(&request.on_progress, 0, total);
        let mut lines: Vec<String> = Vec::with_capacity(total);
        let mut warnings = 0usize;
        let mut translated = 0usize;

        // `buffered` keeps the order of the blocks. Dropping it on an error
        // closes the requests that are still running.
        let mut results = futures_util::stream::iter(0..blocks.len())
            .map(|index| self.translate_block(&job, &blocks[index]))
            .buffered(parallelism(config));
        while let Some((block, failure)) = results.next().await {
            for line in block {
                match line.outcome {
                    Outcome::Unchanged => {}
                    Outcome::Translated => translated += 1,
                    Outcome::Failed => warnings += 1,
                }
                stats = sum_stats(stats, line.stats);
                lines.push(line.text);
            }
            // Until something is translated the pane would show source text.
            if failure.is_none() && translated > 0 {
                emit_partial(&request.on_partial, &compose_through(&chunks, &lines));
            }
            if let Some(error) = failure {
                let partial = abandoned(&chunks, lines, translated, warnings, stats);
                return Err(JobFailure { error, partial });
            }
            report(&request.on_progress, lines.len(), total);
        }
        drop(results);

        if warnings > 0 && translated == 0 {
            return Err(JobFailure::empty(
                TranslationError::new(ErrorKind::Empty).with_detail("model output rejected"),
            ));
        }
        Ok(JobResult {
            text: compose_through(&chunks, &lines),
            warnings,
            stats,
            unchanged: translated == 0,
            ..JobResult::default()
        })
    }

    /// The single prompt for a whole text, when one request can carry it.
    fn whole_prompt(
        &self,
        text: &str,
        request: &TranslateRequest<'_>,
        config: &BackendConfig,
    ) -> Option<(String, u32)> {
        whole_text_prompt(
            text,
            request.source,
            request.source_explicit,
            request.target,
            request.style,
            request.tone,
            config,
        )
    }

    /// Send `text` in one request; `None` when the reply cannot be used.
    async fn translate_whole(
        &self,
        prompt: &str,
        text: &str,
        request: &TranslateRequest<'_>,
        config: &BackendConfig,
        whole: WholeRequest<'_>,
        patience: Duration,
    ) -> Result<Option<WholeReply>, TranslationError> {
        let result = self
            .stream(
                prompt,
                config,
                request.cancel.as_ref(),
                reply_limit(text),
                Some(whole),
                patience,
            )
            .await;
        match result {
            Ok(raw) if raw.exceeded_limit => Ok(None),
            Ok(raw) => Ok(
                validated_lines(&raw.text, text, request.target).map(|lines| WholeReply {
                    lines,
                    stats: raw.stats,
                }),
            ),
            Err(error)
                if error.kind == ErrorKind::Empty
                    || error.status == Some(413)
                    || (error.kind == ErrorKind::Http && is_context_limit(&error.detail)) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Translate one block: together when it has several lines, else per line.
    ///
    /// An error comes with the lines finished before it.
    async fn translate_block(
        &self,
        job: &BlockJob<'_>,
        block: &Block,
    ) -> (Vec<LineResult>, Option<TranslationError>) {
        let source = &job.chunks[block.chunks.clone()];
        let mut ready: Vec<Option<LineResult>> =
            source.iter().map(|chunk| job.known_line(chunk)).collect();
        if block.chunks.len() > 1
            && ready.iter().all(Option::is_none)
            && job.group_failures.load(Ordering::Relaxed) < GROUP_FAILURES
        {
            match self.translate_together(job, block).await {
                Ok(Some(lines)) => ready = lines,
                Ok(None) => {
                    job.group_failures.fetch_add(1, Ordering::Relaxed);
                }
                Err(error) => return (Vec::new(), Some(error)),
            }
        }
        let mut lines = Vec::with_capacity(ready.len());
        for (index, line) in block.chunks.clone().zip(ready) {
            match line {
                Some(line) => lines.push(line),
                None => match self.translate_line(job, index).await {
                    Ok(line) => lines.push(line),
                    Err(error) => return (lines, Some(error)),
                },
            }
        }
        (lines, None)
    }

    /// Translate several lines with one request; `None` when the reply does not
    /// have the same lines. A line without a clean translation is `None` too: it
    /// must not hide behind its neighbours.
    async fn translate_together(
        &self,
        job: &BlockJob<'_>,
        block: &Block,
    ) -> Result<Option<Vec<Option<LineResult>>>, TranslationError> {
        let source = &job.chunks[block.chunks.clone()];
        let bodies: Vec<&str> = source.iter().map(|chunk| chunk.text.as_str()).collect();
        let (texts, stats): (Vec<Option<String>>, _) = if block.wrapped {
            let paragraph = bodies.join(" ");
            let line = self.translate_text_line(job, &paragraph, false).await?;
            if !matches!(line.outcome, Outcome::Translated) {
                return Ok(None);
            }
            match rewrap(&line.text, source) {
                Some(lines) => (lines.into_iter().map(Some).collect(), line.stats),
                None => return Ok(None),
            }
        } else {
            let text = bodies.join("\n");
            let Some((prompt, output_limit)) = self.whole_prompt(&text, job.request, job.config)
            else {
                return Ok(None);
            };
            if job.rejected_whole_prompt == Some(prompt.as_str()) {
                return Ok(None);
            }
            let whole = WholeRequest {
                output_limit,
                on_partial: None,
            };
            let reply = self
                .translate_whole(&prompt, &text, job.request, job.config, whole, job.patience)
                .await?;
            match reply {
                Some(reply) if reply.lines.iter().any(|line| line.accepted().is_some()) => {
                    let line = |line: &Candidate| line.accepted().map(str::to_string);
                    (reply.lines.iter().map(line).collect(), reply.stats)
                }
                _ => return Ok(None),
            }
        };
        if texts.len() != source.len() {
            return Ok(None);
        }
        let mut stats = Some(stats);
        Ok(Some(
            texts
                .into_iter()
                .map(|text| {
                    Some(LineResult {
                        text: text?,
                        outcome: Outcome::Translated,
                        // One request: its timings count once.
                        stats: stats.take().unwrap_or(Some((0, 0.0))),
                    })
                })
                .collect(),
        ))
    }

    /// Translate one chunk of the document.
    async fn translate_line(
        &self,
        job: &BlockJob<'_>,
        index: usize,
    ) -> Result<LineResult, TranslationError> {
        check_cancelled(job.request.cancel.as_ref())?;
        let chunk = &job.chunks[index];
        let body = &chunk.text;
        let is_table = job.table_chunks.binary_search(&index).is_ok();
        let long_table_row = is_table
            && chunk.prefix.chars().count() + body.chars().count() > TextChunker::LINE_LIMIT;
        let (keep, translatable) =
            split_mixed_line(body).unwrap_or_else(|| (String::new(), body.clone()));
        // Code, numbers and addresses pass through untouched. They say nothing
        // about whether the provider works.
        if chunk.is_code || TokenRestorer::contains_only_protected_text(&translatable) {
            return Ok(LineResult::kept(body, Outcome::Unchanged));
        }
        if long_table_row {
            return Ok(LineResult::kept(body, Outcome::Failed));
        }
        if is_table || !chunk.prefix.is_empty() || chunk.is_heading {
            let line = self
                .translate_structured_line(job, chunk, &translatable, is_table)
                .await?;
            return Ok(line.prefixed(&keep));
        }
        let line = self.translate_text_line(job, &translatable, true).await?;
        Ok(line.prefixed(&keep))
    }

    /// Translate prose without a Markdown prefix.
    async fn translate_text_line(
        &self,
        job: &BlockJob<'_>,
        text: &str,
        skip_rejected: bool,
    ) -> Result<LineResult, TranslationError> {
        let options = BlockOptions {
            requires_markdown_structure: false,
            rejected_whole_prompt: job.rejected_whole_prompt.filter(|_| skip_rejected),
            suspect: job.known_suspect(text),
        };
        self.finish_line(job, text, contains_markdown(text), false, options)
            .await
    }

    /// Translate a heading, a list item, a quote or a table row.
    async fn translate_structured_line(
        &self,
        job: &BlockJob<'_>,
        chunk: &TextChunk,
        text: &str,
        is_table: bool,
    ) -> Result<LineResult, TranslationError> {
        let line = format!("{}{}", chunk.prefix, chunk.text);
        let options = BlockOptions {
            requires_markdown_structure: is_table,
            rejected_whole_prompt: job.rejected_whole_prompt,
            suspect: None,
        };
        self.finish_line(
            job,
            text,
            contains_markdown(&line) || is_table,
            chunk.is_heading && !is_table,
            options,
        )
        .await
    }

    /// Run the prompt ladder and restore the protected tokens.
    async fn finish_line(
        &self,
        job: &BlockJob<'_>,
        text: &str,
        preserve_markdown: bool,
        is_heading: bool,
        options: BlockOptions<'_>,
    ) -> Result<LineResult, TranslationError> {
        let is_table = options.requires_markdown_structure;
        let block = match self
            .translate_chunk(text, job, preserve_markdown, is_heading, options)
            .await
        {
            Ok(block) => block,
            Err(error) if error.kind == ErrorKind::Empty => {
                // Swift keeps the source line for this block and warns.
                log::debug!("block left untranslated: {}", error.detail);
                return Ok(LineResult::kept(text, Outcome::Failed));
            }
            Err(error) => return Err(error),
        };
        let Some(restored) = TokenRestorer::restore(text, &block.text)
            .filter(|restored| !is_table || preserves_table_row(text, restored))
        else {
            log::debug!("protected tokens changed in the model output");
            return Ok(LineResult::kept(text, Outcome::Failed));
        };
        Ok(LineResult {
            text: TokenRestorer::preserve_trailing_punctuation(text, &restored),
            outcome: if block.warning {
                Outcome::Failed
            } else {
                Outcome::Translated
            },
            stats: block.stats,
        })
    }

    /// Choose the prompt ladder for one block and translate it.
    async fn translate_chunk(
        &self,
        text: &str,
        job: &BlockJob<'_>,
        preserve_markdown: bool,
        is_heading: bool,
        options: BlockOptions<'_>,
    ) -> Result<BlockResult, TranslationError> {
        let request = job.request;
        let plan = PromptPlan {
            text: text.trim(),
            target: request.target,
            source: request.source,
            source_explicit: request.source_explicit,
            style: request.style,
            tone: request.tone,
            family: PromptFamily::for_model(&job.config.model),
            is_heading,
            preserve_markdown,
        };
        self.buffered_translation(plan, job, options).await
    }

    /// Try every prompt (with lowered-temperature retries) until one validates.
    async fn buffered_translation(
        &self,
        plan: PromptPlan<'_>,
        job: &BlockJob<'_>,
        options: BlockOptions<'_>,
    ) -> Result<BlockResult, TranslationError> {
        let source = plan.text;
        let request = job.request;
        let max_bytes = reply_limit(source);
        let mut selector = CandidateSelector::after(options.suspect);
        // Timings of the answer that may still turn out to be the translation.
        let mut suspect_stats = options.suspect.map(|_| Some((0, 0.0)));

        for (index, prompt) in plan.ladder().into_iter().enumerate() {
            let prompt = with_source_language(prompt, plan.source_hint());
            if options.rejected_whole_prompt == Some(prompt.as_str()) {
                continue;
            }
            let attempts = if index == 0 { 3 } else { 2 };
            for attempt in 0..attempts {
                if attempt > 0 {
                    sleep_or_cancel(RETRY_DELAY, request.cancel.as_ref()).await?;
                }
                let retry_config = retry_config(job.config, attempt);
                let raw = self
                    .collect_candidate(&prompt, &retry_config, max_bytes, job)
                    .await?;
                let mut candidate = validated(&raw.text, source, request.target, false);
                if let Candidate::Accept(clean) | Candidate::Suspicious(clean) = &candidate {
                    if options.requires_markdown_structure
                        && (markdown_structure(clean) != markdown_structure(source)
                            || !preserves_table_row(source, clean))
                    {
                        candidate = Candidate::Reject;
                    }
                }
                let is_odd = matches!(candidate, Candidate::Suspicious(_));
                let stats = match candidate {
                    Candidate::Accept(_) => raw.stats,
                    Candidate::Suspicious(_) => *suspect_stats.get_or_insert(raw.stats),
                    Candidate::Reject => suspect_stats.flatten(),
                };
                if let Some(text) = selector.offer(candidate) {
                    return Ok(BlockResult {
                        text,
                        warning: false,
                        stats,
                    });
                }
                log::debug!("no clean model output yet (prompt {index}, attempt {attempt})");
                if is_odd {
                    // Another wording tells a translation from a habit.
                    break;
                }
            }
        }
        if let Some(text) = selector.into_suspect() {
            return Ok(BlockResult {
                text,
                warning: false,
                stats: suspect_stats.flatten(),
            });
        }

        if !options.requires_markdown_structure {
            if let Some(segmented) = self.sentence_fallback(plan, job).await? {
                return Ok(segmented);
            }
        }
        Err(TranslationError::new(ErrorKind::Empty).with_detail("model output rejected"))
    }

    /// Translate sentence by sentence when the whole block keeps failing.
    async fn sentence_fallback(
        &self,
        plan: PromptPlan<'_>,
        job: &BlockJob<'_>,
    ) -> Result<Option<BlockResult>, TranslationError> {
        let source = plan.text;
        let request = job.request;
        if source.contains("http") || source.contains("](") || source.contains('`') {
            return Ok(None);
        }
        let pieces = TextChunker::split_sentences(source);
        if pieces.len() <= 1 {
            return Ok(None);
        }

        let mut translated: Vec<String> = Vec::with_capacity(pieces.len());
        let mut failures = 0usize;
        let mut stats = Some((0, 0.0));
        for piece in &pieces {
            check_cancelled(request.cancel.as_ref())?;
            let prompts = if let Some(prompt) = plan.gemma_prompt(piece) {
                vec![prompt]
            } else {
                unique_prompts(vec![
                    PromptBuilder::plain_prompt(piece, request.target.english_name),
                    PromptBuilder::prompt(
                        piece,
                        TranslationStyle::Natural,
                        TranslationTone::Standard,
                        request.target.english_name,
                        false,
                    ),
                    PromptBuilder::prompt(
                        piece,
                        TranslationStyle::Literal,
                        TranslationTone::Standard,
                        request.target.english_name,
                        false,
                    ),
                ])
            };
            let mut selector = CandidateSelector::default();
            let mut success: Option<String> = None;
            for prompt in &prompts {
                let retry = retry_config(job.config, 1);
                let prompt = with_source_language(prompt.clone(), plan.source_hint());
                let raw = self
                    .collect_candidate(&prompt, &retry, reply_limit(piece), job)
                    .await?;
                success = selector.offer(validated(&raw.text, piece, request.target, false));
                if success.is_some() {
                    stats = sum_stats(stats, raw.stats);
                    break;
                }
            }
            let success = success.or_else(|| selector.into_suspect());
            match success {
                Some(text) => translated.push(text),
                None => {
                    translated.push(piece.clone());
                    failures += 1;
                }
            }
        }

        if failures >= pieces.len() {
            return Ok(None);
        }
        Ok(Some(BlockResult {
            text: translated.join(" "),
            warning: failures > 0,
            stats,
        }))
    }

    /// One streamed candidate; a length-cut response becomes empty text.
    async fn collect_candidate(
        &self,
        prompt: &str,
        config: &BackendConfig,
        max_bytes: usize,
        job: &BlockJob<'_>,
    ) -> Result<ChatResult, TranslationError> {
        let cancel = job.request.cancel.as_ref();
        match self
            .stream(prompt, config, cancel, max_bytes, None, job.patience)
            .await
        {
            // Python's `_collect_with_retry` raises `empty` for a byte-cap
            // overrun and `_collect_candidate` turns *any* `empty` into an
            // empty candidate, so the prompt ladder keeps going. Doing
            // otherwise would keep the source line, count a warning and might
            // even switch the whole job to the fallback provider.
            Ok(result) if result.exceeded_limit => {
                log::debug!("candidate exceeded the byte budget: treated as empty");
                Ok(ChatResult::default())
            }
            Ok(result) => Ok(result),
            Err(error) if error.kind == ErrorKind::Empty => {
                log::debug!("candidate rejected by the provider: {}", error.detail);
                Ok(ChatResult::default())
            }
            Err(error) => Err(error),
        }
    }

    /// One chat completion, sent again when it failed on the way.
    ///
    /// A busy provider (429, 5xx) and a broken connection are worth two more
    /// attempts. `Retry-After` is honoured up to `patience`.
    async fn stream(
        &self,
        prompt: &str,
        config: &BackendConfig,
        cancel: Option<&CancelFlag>,
        max_bytes: usize,
        whole: Option<WholeRequest<'_>>,
        patience: Duration,
    ) -> Result<ChatResult, TranslationError> {
        let mut retries = 0;
        loop {
            let client = self.client(config);
            let error = match stream_chat(client, prompt, config, cancel, max_bytes, whole).await {
                Err(error) if error.transient && retries < TRANSIENT_RETRIES => error,
                result => return result,
            };
            let delay = error
                .status
                .and_then(|_| retry_delay(&error.detail, SystemTime::now()))
                .unwrap_or(Duration::from_secs(1 << retries));
            if delay > patience {
                return Err(error);
            }
            log::info!("request failed ({error}); trying again in {delay:?}");
            sleep_or_cancel(delay, cancel).await?;
            retries += 1;
        }
    }

    /// One rewrite attempt, cleaned and rejected when empty.
    async fn rewrite_once(
        &self,
        prompt: &str,
        config: &BackendConfig,
        cancel: Option<&CancelFlag>,
        on_progress: &Option<crate::request::ProgressFn>,
    ) -> Result<ChatResult, TranslationError> {
        report(on_progress, 0, 1);
        let result = self
            .stream(
                prompt,
                config,
                cancel,
                REWRITE_MAX_BYTES,
                None,
                MAX_PATIENCE,
            )
            .await?;
        if result.exceeded_limit {
            return Err(
                TranslationError::new(ErrorKind::Empty).with_detail("rewrite output too long")
            );
        }
        let cleaned = OutputSanitizer::clean(&result.text);
        if cleaned.is_empty() {
            return Err(
                TranslationError::new(ErrorKind::Empty).with_detail("rewrite returned nothing")
            );
        }
        report(on_progress, 1, 1);
        Ok(ChatResult {
            text: cleaned,
            ..result
        })
    }
}

// -------------------------------------------------------------------- typing

/// Everything the blocks of one job share.
struct BlockJob<'a> {
    request: &'a TranslateRequest<'a>,
    config: &'a BackendConfig,
    chunks: &'a [TextChunk],
    table_chunks: &'a [usize],
    rejected_whole_prompt: Option<&'a str>,
    /// Lines of a reply to the whole text that was not clean throughout.
    known: HashMap<String, Candidate>,
    /// Replies that did not keep the lines apart; after a few the model is only
    /// asked line by line.
    group_failures: AtomicUsize,
    patience: Duration,
}

impl BlockJob<'_> {
    /// The clean translation of a line that is already there.
    fn known_line(&self, chunk: &TextChunk) -> Option<LineResult> {
        // Code and numbers in the reply prove nothing about the provider.
        if chunk.is_code || TokenRestorer::contains_only_protected_text(&chunk.text) {
            return None;
        }
        let line = self.known.get(&format!("{}{}", chunk.prefix, chunk.text))?;
        Some(LineResult {
            text: line.accepted()?.strip_prefix(&chunk.prefix)?.to_string(),
            outcome: Outcome::Translated,
            // The request is already counted.
            stats: Some((0, 0.0)),
        })
    }

    /// The first odd answer for a line of prose.
    fn known_suspect(&self, text: &str) -> Option<&str> {
        match self.known.get(text)? {
            Candidate::Suspicious(answer) => Some(answer),
            _ => None,
        }
    }
}

/// Options of the prompt ladder.
#[derive(Clone, Copy)]
struct BlockOptions<'a> {
    requires_markdown_structure: bool,
    rejected_whole_prompt: Option<&'a str>,
    /// An odd answer the model has already given.
    suspect: Option<&'a str>,
}

/// One translated block.
struct BlockResult {
    text: String,
    warning: bool,
    stats: Option<GenerationStats>,
}

/// What happened to one line.
#[derive(Clone, Copy)]
enum Outcome {
    /// Nothing to translate.
    Unchanged,
    Translated,
    /// Left in the source language, at least in part.
    Failed,
}

/// One finished line of the document, without its Markdown prefix.
struct LineResult {
    text: String,
    outcome: Outcome,
    stats: Option<GenerationStats>,
}

impl LineResult {
    /// A line that stays as it is in the source.
    fn kept(text: &str, outcome: Outcome) -> Self {
        Self {
            text: text.to_string(),
            outcome,
            stats: Some((0, 0.0)),
        }
    }

    fn prefixed(mut self, keep: &str) -> Self {
        self.text.insert_str(0, keep);
        self
    }
}

/// One finished job, before the public output is built.
#[derive(Default)]
struct JobResult {
    text: String,
    warnings: usize,
    stats: Option<GenerationStats>,
    /// The translated beginning of a job that stopped early.
    finished: String,
    /// Nothing needed a translation.
    unchanged: bool,
}

impl JobResult {
    fn into_output(
        self,
        started: Instant,
        used_fallback: bool,
        interrupted_by: Option<TranslationError>,
    ) -> TranslationOutput {
        TranslationOutput {
            text: self.text,
            warnings: self.warnings,
            tokens_per_second: rate(self.stats),
            duration_ms: Some(elapsed_ms(started)),
            used_fallback,
            interrupted_by,
            finished: self.finished,
            unchanged: self.unchanged,
        }
    }
}

/// A job that could not finish, together with the part that was translated.
struct JobFailure {
    error: TranslationError,
    partial: JobResult,
}

impl JobFailure {
    /// A failure before anything was translated.
    fn empty(error: TranslationError) -> Self {
        Self {
            error,
            partial: JobResult::default(),
        }
    }

    /// A reply in one piece has no finished blocks: what the user has already
    /// read of it is the result.
    fn keep_preview(&mut self, shown: &Preview) {
        if self.partial.finished.is_empty() {
            self.partial.finished = shown.text();
            self.partial.text.clone_from(&self.partial.finished);
        }
    }

    /// The finished part with the reason it ends there, or just the reason.
    fn into_result(
        self,
        started: Instant,
        used_fallback: bool,
    ) -> Result<TranslationOutput, TranslationError> {
        if self.partial.finished.trim().is_empty() {
            return Err(self.error);
        }
        Ok(self
            .partial
            .into_output(started, used_fallback, Some(self.error)))
    }
}

/// The text a job has shown so far.
#[derive(Clone, Default)]
struct Preview(Arc<Mutex<String>>);

impl Preview {
    fn text(&self) -> String {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// `request` with a partial callback that records the text and passes it on.
    /// The fallback gets the text on screen as `kept`: it stays until there is a
    /// longer one.
    fn watch<'a>(
        &self,
        request: &TranslateRequest<'a>,
        kept: Option<&str>,
    ) -> TranslateRequest<'a> {
        let on_partial = request.on_partial.clone().map(|callback| -> PartialFn {
            let shown = Arc::clone(&self.0);
            let is_fallback = kept.is_some();
            let kept = kept.unwrap_or_default().to_string();
            let replaced = AtomicBool::new(kept.is_empty());
            let label = request.fallback_shown.clone();
            let show = move |text: &str, by_fallback: bool| {
                if let Some(label) = &label {
                    label.store(by_fallback, Ordering::SeqCst);
                }
                callback(text);
            };
            Arc::new(move |text: &str| {
                *shown.lock().unwrap_or_else(|p| p.into_inner()) = text.to_string();
                if kept.is_empty() || is_longer(text, &kept) {
                    replaced.store(true, Ordering::Relaxed);
                    show(text, is_fallback);
                } else if replaced.swap(false, Ordering::Relaxed) {
                    show(&kept, false);
                }
            })
        });
        TranslateRequest {
            on_partial,
            on_progress: request.on_progress.clone(),
            cancel: request.cancel.clone(),
            fallback_shown: request.fallback_shown.clone(),
            ..*request
        }
    }
}

fn is_longer(text: &str, other: &str) -> bool {
    text.chars().count() > other.chars().count()
}

/// A reply with the same lines as its source.
struct WholeReply {
    lines: Vec<Candidate>,
    stats: Option<GenerationStats>,
}

/// One streamed candidate.
#[derive(Default)]
struct ChatResult {
    text: String,
    stats: Option<GenerationStats>,
    exceeded_limit: bool,
}

#[derive(Clone, Copy)]
struct WholeRequest<'a> {
    output_limit: u32,
    on_partial: Option<&'a PartialFn>,
}

// ----------------------------------------------------------------- streaming

/// Stream one chat completion and accumulate its text.
///
/// The read timeout is configured on the client (180 s); the cancel flag is
/// polled every [`CANCEL_POLL`] while waiting for bytes, so a cancel drops the
/// response instead of waiting for the provider.
async fn stream_chat(
    client: &Client,
    prompt: &str,
    config: &BackendConfig,
    cancel: Option<&CancelFlag>,
    max_bytes: usize,
    whole: Option<WholeRequest<'_>>,
) -> Result<ChatResult, TranslationError> {
    if config.model.trim().is_empty() {
        return Err(TranslationError::new(ErrorKind::Model));
    }
    if config.requires_api_key && config.api_key.is_empty() {
        return Err(TranslationError::new(ErrorKind::Unauthorized).with_detail("api_key"));
    }
    check_cancelled(cancel)?;

    let base = config.compatible_base();
    let (url, protocol) = chat_endpoint(&base, config.kind);
    validate_url(&url, &base)?;
    let headers = json_headers(config, &base)?;
    let request = client.post(&url).headers(headers);
    let output_limit = whole.as_ref().map(|request| request.output_limit);
    let (request, requests_usage) = match config.kind {
        BackendKind::Ollama => (
            request.json(&ollama_body(prompt, config).with_output_limit(output_limit)),
            false,
        ),
        BackendKind::OpenAI => {
            let body = openai_body(prompt, config).with_output_limit(output_limit);
            (request.json(&body), body.requests_usage())
        }
    };

    // The request itself must be cancellable: a server that accepts the
    // connection and stalls would otherwise keep the Cancel button inert for
    // the whole connect + read timeout.
    let sent = tokio::select! {
        biased;
        () = cancel_signal(cancel) => return Err(TranslationError::new(ErrorKind::Cancelled)),
        result = request.send() => result,
    };
    let mut response = sent.map_err(|error| request_error(&error, &base))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        if whole.is_some() && matches!(status, 400 | 422) {
            // Chat APIs normally send a small JSON error body for a context limit.
            let first_chunk = tokio::select! {
                biased;
                () = cancel_signal(cancel) => return Err(TranslationError::new(ErrorKind::Cancelled)),
                chunk = response.chunk() => chunk,
            };
            if let Ok(Some(bytes)) = first_chunk {
                let body = String::from_utf8_lossy(&bytes[..bytes.len().min(16_384)]);
                if is_context_limit(&body) {
                    return Err(
                        TranslationError::new(ErrorKind::Empty).with_detail("context limit")
                    );
                }
            }
        }
        let detail = status_detail(status, &response, config);
        return Err(http_error(status, &detail));
    }

    let mut reader = LineReader::default();
    let mut emitter = Emitter::new(
        max_bytes,
        whole.as_ref().and_then(|request| request.on_partial),
    );
    let mut server_stats = None;
    let mut finished = false;
    let mut stream_terminal = false;

    'stream: loop {
        check_cancelled(cancel)?;
        let next = tokio::select! {
            biased;
            () = cancel_signal(cancel) => return Err(TranslationError::new(ErrorKind::Cancelled)),
            chunk = response.chunk() => chunk,
        };
        let bytes = match next {
            Ok(Some(bytes)) => bytes,
            Ok(None) => break,
            // The answer is complete even if the optional stats trailer is lost.
            Err(_) if finished => break,
            Err(error) => {
                // A preview the user is reading is not taken back.
                let shown = whole.is_some_and(|whole| whole.on_partial.is_some())
                    && !emitter.budget.text().is_empty();
                return Err(stream_error(&error, cancel).transient(!shown));
            }
        };
        reader.push(&bytes);
        while let Some(line) = reader.next_line()? {
            if line.trim().is_empty() {
                continue;
            }
            let (terminal, stats) = consume(protocol, &line, &mut emitter, finished)?;
            server_stats = stats.or(server_stats);
            finished |= terminal;
            // A requested usage trailer may follow the choice's finish_reason.
            stream_terminal = finished
                && (!requests_usage
                    || emitter.stopped
                    || server_stats.is_some()
                    || openai_trailer(&line));
            if stream_terminal {
                break 'stream;
            }
        }
    }

    // A terminal frame may arrive without its trailing newline.
    if !stream_terminal {
        if let Some(line) = reader.finish() {
            if !line.trim().is_empty() {
                let (terminal, stats) = consume(protocol, &line, &mut emitter, finished)?;
                server_stats = stats.or(server_stats);
                finished |= terminal;
            }
        }
    }

    check_cancelled(cancel)?;
    if !finished {
        let shown = whole.is_some_and(|whole| whole.on_partial.is_some())
            && !emitter.budget.text().is_empty();
        return Err(TranslationError::new(ErrorKind::Interrupted)
            .with_detail("stream ended without a terminal event")
            .transient(!shown));
    }

    Ok(ChatResult {
        text: emitter.budget.text(),
        stats: server_stats,
        exceeded_limit: emitter.budget.exceeded_limit() || whole.is_some() && emitter.stopped,
    })
}

fn is_context_limit(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    [
        "context_length_exceeded",
        "maximum context length",
        "context window exceeded",
        "exceeds the context window",
        "too many input tokens",
        "input is too long",
        "input too long",
        "prompt too long",
        "prompt is too long",
    ]
    .iter()
    .any(|message| detail.contains(message))
}

/// Feed one frame to the protocol decoder with the stream accumulator.
fn consume(
    protocol: Protocol,
    line: &str,
    emitter: &mut Emitter<'_>,
    finished: bool,
) -> Result<crate::wire::FrameOutcome, TranslationError> {
    let mut emit = |piece: &str| finished || emitter.emit(piece);
    match protocol {
        Protocol::Ollama => consume_ollama(line, &mut emit),
        Protocol::OpenAi => consume_openai(line, &mut emit),
    }
}

/// Accumulates streamed text for one response.
struct Emitter<'a> {
    budget: OutputBudget,
    stopped: bool,
    on_partial: Option<&'a PartialFn>,
    last_preview: Option<Instant>,
}

impl<'a> Emitter<'a> {
    fn new(max_bytes: usize, on_partial: Option<&'a PartialFn>) -> Self {
        Self {
            budget: OutputBudget::new(max_bytes),
            stopped: false,
            on_partial,
            last_preview: None,
        }
    }

    /// Append one piece; returns `false` when generation must stop.
    fn emit(&mut self, piece: &str) -> bool {
        self.stopped = !self.budget.append(piece);
        if let Some(callback) = self.on_partial.filter(|_| !self.stopped) {
            let now = Instant::now();
            if self
                .last_preview
                .is_none_or(|last| now.duration_since(last) >= PREVIEW_INTERVAL)
            {
                self.last_preview = Some(now);
                callback(&self.budget.text());
            }
        }
        !self.stopped
    }
}

/// Byte buffer that yields complete lines, including a final unterminated one.
#[derive(Default)]
struct LineReader {
    buffer: Vec<u8>,
}

impl LineReader {
    fn push(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// Next line, splitting on `\n`, `\r\n` and a bare `\r`.
    ///
    /// `requests.Response.iter_lines()` uses universal newlines, so a server
    /// that terminates NDJSON or SSE frames with a bare CR must still work. A
    /// trailing `\r` is held back until the next byte arrives (it may be the
    /// first half of `\r\n`); [`Self::finish`] treats it as a terminator at EOF.
    fn next_line(&mut self) -> Result<Option<String>, TranslationError> {
        let mut index = 0;
        while index < self.buffer.len() {
            match self.buffer[index] {
                b'\n' => {
                    if index > MAX_LINE_BYTES {
                        return Err(line_too_long());
                    }
                    return Ok(Some(self.take_line(index, 1)));
                }
                b'\r' => {
                    if index + 1 < self.buffer.len() {
                        if index > MAX_LINE_BYTES {
                            return Err(line_too_long());
                        }
                        let width = if self.buffer[index + 1] == b'\n' {
                            2
                        } else {
                            1
                        };
                        return Ok(Some(self.take_line(index, width)));
                    }
                    break;
                }
                _ => index += 1,
            }
        }
        if self.buffer.len() > MAX_LINE_BYTES {
            // A server that never terminates a line must not grow the buffer
            // without bound; the response is unusable either way.
            return Err(line_too_long());
        }
        Ok(None)
    }

    /// Remove and return the line ending at `end`, consuming `width` bytes of
    /// the terminator.
    fn take_line(&mut self, end: usize, width: usize) -> String {
        let line: Vec<u8> = self.buffer[..end].to_vec();
        self.buffer.drain(..end + width);
        String::from_utf8_lossy(&line).into_owned()
    }

    fn finish(&mut self) -> Option<String> {
        if self.buffer.is_empty() {
            return None;
        }
        let mut line = std::mem::take(&mut self.buffer);
        trim_carriage_return(&mut line);
        Some(String::from_utf8_lossy(&line).into_owned())
    }
}

/// The error returned when one streamed line grows past [`MAX_LINE_BYTES`].
fn line_too_long() -> TranslationError {
    TranslationError::new(ErrorKind::Unexpected).with_detail("stream line exceeds the 4 MiB limit")
}

fn trim_carriage_return(line: &mut Vec<u8>) {
    if line.last() == Some(&b'\r') {
        line.pop();
    }
}

// -------------------------------------------------------------------- support

/// Endpoint and base URL validation shared with the probe.
pub(crate) fn validate_url(url: &str, base: &str) -> Result<(), TranslationError> {
    match reqwest::Url::parse(url) {
        Ok(parsed)
            if matches!(parsed.scheme(), "http" | "https")
                && parsed.host_str().is_some_and(|host| !host.is_empty()) =>
        {
            Ok(())
        }
        _ => Err(TranslationError::new(ErrorKind::InvalidUrl).with_detail(base)),
    }
}

/// Map a `reqwest` send error to a typed failure.
pub(crate) fn request_error(error: &reqwest::Error, base: &str) -> TranslationError {
    if error.is_builder() {
        TranslationError::new(ErrorKind::InvalidUrl).with_detail(base)
    } else {
        // A refused connection stays refused; one that broke may work again.
        TranslationError::new(ErrorKind::Connection)
            .with_detail(base)
            .transient(!error.is_connect() && !error.is_timeout())
    }
}

/// Map an error raised while reading the response body.
fn stream_error(error: &reqwest::Error, cancel: Option<&CancelFlag>) -> TranslationError {
    if is_cancelled(cancel) {
        return TranslationError::new(ErrorKind::Cancelled);
    }
    TranslationError::new(ErrorKind::Interrupted).with_detail(error.to_string())
}

/// The wait a `Retry-After` value asks for: seconds or an HTTP date.
fn retry_delay(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<f64>() {
        return Duration::try_from_secs_f64(seconds).ok();
    }
    let at = UNIX_EPOCH + Duration::from_secs(http_date(value)?);
    Some(at.duration_since(now).unwrap_or_default())
}

/// Unix time of an HTTP date such as `Sun, 06 Nov 1994 08:49:37 GMT`.
fn http_date(value: &str) -> Option<u64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let parts: Vec<&str> = value.split_whitespace().collect();
    let [_, day, month, year, time, "GMT" | "UTC"] = parts[..] else {
        return None;
    };
    let day: u64 = day.parse().ok().filter(|day| (1..=31).contains(day))?;
    let month = MONTHS.iter().position(|name| *name == month)? as u64;
    let year: u64 = year
        .parse()
        .ok()
        .filter(|year| (1970..=9999).contains(year))?;
    let mut seconds = 0;
    let mut fields = 0;
    for field in time.split(':') {
        seconds = seconds * 60 + field.parse::<u64>().ok().filter(|field| *field <= 60)?;
        fields += 1;
    }
    if fields != 3 {
        return None;
    }
    // Days since 1970 of a year that starts in March: leap days come last.
    let shifted_year = if month < 2 { year - 1 } else { year };
    let shifted_month = (month + 10) % 12;
    let days = 365 * shifted_year + shifted_year / 4 - shifted_year / 100
        + shifted_year / 400
        + (153 * shifted_month + 2) / 5
        + day
        - 1;
    Some((days - 719_468) * 86_400 + seconds)
}

/// Protocol specific `detail` for a failed status (Retry-After or model id).
fn status_detail(status: u16, response: &reqwest::Response, config: &BackendConfig) -> String {
    if status == 429 || status >= 500 {
        response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string()
    } else if status == 404 {
        config.model.clone()
    } else {
        String::new()
    }
}

fn is_cancelled(cancel: Option<&CancelFlag>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn check_cancelled(cancel: Option<&CancelFlag>) -> Result<(), TranslationError> {
    if is_cancelled(cancel) {
        Err(TranslationError::new(ErrorKind::Cancelled))
    } else {
        Ok(())
    }
}

/// Resolve when the cancel flag is set; never resolves without a flag.
async fn cancel_signal(cancel: Option<&CancelFlag>) {
    match cancel {
        Some(flag) => loop {
            if flag.load(Ordering::Relaxed) {
                return;
            }
            tokio::time::sleep(CANCEL_POLL).await;
        },
        None => std::future::pending::<()>().await,
    }
}

/// Sleep, but wake up immediately when the job is cancelled.
async fn sleep_or_cancel(
    duration: Duration,
    cancel: Option<&CancelFlag>,
) -> Result<(), TranslationError> {
    if cancel.is_none() {
        tokio::time::sleep(duration).await;
        return Ok(());
    }
    tokio::select! {
        biased;
        () = cancel_signal(cancel) => Err(TranslationError::new(ErrorKind::Cancelled)),
        () = tokio::time::sleep(duration) => Ok(()),
    }
}

/// Second and later attempts lower the temperature to at most 0.3.
fn retry_config(config: &BackendConfig, attempt: usize) -> BackendConfig {
    let mut retry = config.clone();
    if attempt > 0 {
        retry.temperature = retry.temperature.min(0.3);
    }
    retry
}

/// True when two configurations address the same endpoint and model.
///
/// The pointer comparison the Python code uses only works because both sides
/// share one object; two separately built configurations for the same server
/// must not be retried as if one were a fallback.
fn same_endpoint(left: &BackendConfig, right: &BackendConfig) -> bool {
    left.compatible_base() == right.compatible_base() && left.model == right.model
}

/// Fallback configuration only when it addresses a different endpoint.
fn distinct_fallback<'a>(request: &TranslateRequest<'a>) -> Option<&'a BackendConfig> {
    let fallback = request.fallback?;
    if same_endpoint(fallback, request.config) {
        None
    } else {
        Some(fallback)
    }
}

/// The document at the moment a job stopped: finished lines, then the source.
///
/// The remaining lines count as warnings, so the caller has a complete document
/// with an accurate number of lines left in the source language.
fn abandoned(
    chunks: &[TextChunk],
    mut lines: Vec<String>,
    translated: usize,
    mut warnings: usize,
    stats: Option<GenerationStats>,
) -> JobResult {
    let finished = if translated > 0 {
        compose_through(chunks, &lines)
    } else {
        String::new()
    };
    for chunk in &chunks[lines.len()..] {
        lines.push(chunk.text.clone());
        warnings += 1;
    }
    JobResult {
        text: compose_through(chunks, &lines),
        warnings,
        stats,
        finished,
        unchanged: false,
    }
}

/// Recompose the finished lines of the document.
fn compose_through(chunks: &[TextChunk], lines: &[String]) -> String {
    TextChunker::compose(&chunks[..lines.len()], lines).unwrap_or_default()
}

/// Byte cap for the reply to `source`.
fn reply_limit(source: &str) -> usize {
    text_weight(source)
        .saturating_mul(4)
        .saturating_add(100)
        .max(200)
        * 4
}

/// Blocks to translate at the same time: a local model answers one by one.
fn parallelism(config: &BackendConfig) -> usize {
    if config.is_local_endpoint() {
        1
    } else {
        REMOTE_PARALLELISM
    }
}

/// Report an aggregate only when every accepted response has server timings.
fn sum_stats(
    total: Option<GenerationStats>,
    sample: Option<GenerationStats>,
) -> Option<GenerationStats> {
    let ((tokens, seconds), (more_tokens, more_seconds)) = total.zip(sample)?;
    Some((tokens.saturating_add(more_tokens), seconds + more_seconds))
}

fn rate(stats: Option<GenerationStats>) -> Option<f64> {
    let (tokens, seconds) = stats?;
    let rate = tokens as f64 / seconds;
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn report(callback: &Option<crate::request::ProgressFn>, completed: usize, total: usize) {
    let Some(callback) = callback else {
        return;
    };
    let result =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(completed, total)));
    if result.is_err() {
        log::error!("progress callback panicked");
    }
}

fn emit_partial(callback: &Option<crate::request::PartialFn>, text: &str) {
    let Some(callback) = callback else {
        return;
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(text)));
    if result.is_err() {
        log::error!("partial callback panicked");
    }
}

/// The "improve text" instruction used by the Write tab.
fn rewrite_prompt(text: &str, language: &str) -> String {
    format!(
        "You are an editor. Rewrite the following text in {language}. Improve clarity, \
         grammar, tone and style. Preserve the meaning, Markdown syntax, lists and line \
         breaks. Return only the rewritten text, without explanations or quotes.\n\n{text}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retry_time_is_a_number_of_seconds_or_a_date() {
        let now = UNIX_EPOCH + Duration::from_secs(784_111_777);
        for (value, seconds) in [
            ("7", Some(7.0)),
            (" 1.5 ", Some(1.5)),
            ("Sun, 06 Nov 1994 08:49:37 GMT", Some(0.0)),
            ("Sun, 06 Nov 1994 08:49:57 GMT", Some(20.0)),
            ("Sun, 06 Nov 1994 08:00:00 GMT", Some(0.0)),
            ("Fri, 01 Mar 1996 00:00:00 GMT", Some(41_526_623.0)),
            ("-1", None),
            ("", None),
            ("soon", None),
            ("Sun, 06 Nov 1994 08:49 GMT", None),
        ] {
            let delay = retry_delay(value, now).map(|delay| delay.as_secs_f64());
            assert_eq!(delay, seconds, "{value}");
        }
    }
}
