//! One author action sends at most one text request. Do not use the general translation
//! client's retry/fallback loop here; cancellation drops the in-flight header/body future.
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use dub_llm::{
    openrouter::{Capability, ModelProfile},
    LlamaServer,
};
use reqwest::Url;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::app::llm::{start_local_llama, LlmOpen, Target};
use crate::engines::models::{self, LlmBackend};

const MAX_RESPONSE: usize = 512 * 1024;
const CANCEL_POLL: Duration = Duration::from_millis(25);

pub(super) struct Route {
    url: Url,
    model: Option<String>,
    key: Option<String>,
    cloud: Option<ModelProfile>,
    // Holds the job-tracked sidecar; its Drop kills and waits even on HTTP cancellation.
    local_server: Option<LlamaServer>,
}

fn invalid() -> String {
    t!("voice-transfer-assistant-response")
}

fn endpoint(base: &str) -> Result<Url, String> {
    let parsed = Url::parse(base.trim()).map_err(|_| t!("voice-transfer-provider"))?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(t!("voice-transfer-provider"));
    }
    if parsed.path_segments().is_some_and(|s| {
        let parts: Vec<_> = s.collect();
        parts.windows(2).any(|pair| pair == ["mcp", "agent-llm"])
    }) {
        return Err(t!("voice-transfer-agent-disabled"));
    }
    Url::parse(&format!(
        "{}/v1/chat/completions",
        dub_llm::server_base(base)
    ))
    .map_err(|_| invalid())
}

impl Route {
    pub(super) fn open(target: &Target, open: &LlmOpen<'_>) -> Result<Self, String> {
        let (url, model, key, cloud, local) = match target.backend {
            LlmBackend::Agent => return Err(t!("voice-transfer-agent-disabled")),
            LlmBackend::Local => {
                let server = start_local_llama(open, false)?;
                (endpoint(server.base_url())?, None, None, None, Some(server))
            }
            LlmBackend::Server => {
                let url = endpoint(&target.url)?;
                if target.model.trim().is_empty() {
                    return Err(t!(
                        "llm-local-no-text-model",
                        url = url.origin().ascii_serialization()
                    ));
                }
                let key = crate::platform::credentials::local_server_key_for(&target.url);
                (url, Some(target.model.clone()), key, None, None)
            }
            LlmBackend::OpenRouter => {
                if target.model.trim().is_empty() {
                    return Err(t!("llm-openrouter-no-text-model"));
                }
                let key = models::openrouter_key().ok_or_else(|| t!("llm-openrouter-no-key"))?;
                // Only read an existing catalogue. Updating it here would add another network wait.
                let entry =
                    crate::integrations::openrouter::cached_model(open.models_root, &target.model);
                if entry
                    .as_ref()
                    .is_some_and(|m| !m.supports(Capability::Text))
                {
                    return Err(t!("llm-openrouter-not-text", model = target.model.clone()));
                }
                (
                    endpoint("https://openrouter.ai/api")?,
                    Some(target.model.clone()),
                    Some(key),
                    Some(entry.map(|m| m.profile()).unwrap_or_default()),
                    None,
                )
            }
        };
        Ok(Self {
            url,
            model,
            key,
            cloud,
            local_server: local,
        })
    }

    fn payload(&self, system: &str, input: &Value, schema: &Value) -> Value {
        let mut body = json!({"messages":[{"role":"system","content":system},
            {"role":"user","content":input.to_string()}],"max_tokens":512,"stream":false});
        if let Some(model) = &self.model {
            body["model"] = json!(model);
        }
        for (name, value) in [("temperature", 0.6), ("top_p", 0.9)] {
            if self.cloud.as_ref().is_none_or(|p| p.accepts(name)) {
                body[name] = json!(value);
            }
        }
        if let Some(profile) = &self.cloud {
            if let Some(reasoning) = &profile.reasoning {
                if reasoning.mandatory {
                    let mut control = json!({"exclude":true});
                    if let Some(effort) = reasoning.effort_for(Some("low")) {
                        control["effort"] = json!(effort);
                    }
                    body["reasoning"] = control;
                    body["max_tokens"] = json!(4608);
                } else {
                    body["reasoning"] = json!({"enabled":false});
                }
            }
        } else {
            body["chat_template_kwargs"] = json!({"enable_thinking":false});
        }
        if self.cloud.as_ref().is_none_or(|p| {
            p.supported_parameters
                .iter()
                .any(|s| s == "structured_outputs" || s == "response_format")
        }) {
            body["response_format"] = json!({"type":"json_schema","json_schema":{"name":"answer","strict":true,"schema":schema}});
            if self.cloud.is_some() {
                body["provider"] = json!({"require_parameters":true});
            }
        }
        body
    }

    pub(super) fn complete<T: DeserializeOwned>(
        &self,
        system: &str,
        input: &Value,
        schema: &Value,
        stop: Option<&AtomicBool>,
    ) -> Result<T, String> {
        // The queue calls this on spawn_blocking. Drive the request here, never detach it.
        // Dropping a private runtime on cancel could wait for an outstanding OS DNS lookup.
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| invalid())?;
        runtime.block_on(self.exchange(self.payload(system, input, schema), stop))
    }

    async fn exchange<T: DeserializeOwned>(
        &self,
        payload: Value,
        stop: Option<&AtomicBool>,
    ) -> Result<T, String> {
        let stopped = || stop.is_some_and(|s| s.load(Ordering::Acquire));
        if stopped() {
            return Err(crate::jobs::CANCELLED.into());
        }
        let cancel = async {
            if stop.is_none() {
                std::future::pending::<()>().await;
            }
            while !stopped() {
                tokio::time::sleep(CANCEL_POLL).await;
            }
        };
        let send = async {
            let builder = if self.local_server.is_some() {
                reqwest::Client::builder().no_proxy()
            } else {
                dub_llm::net::async_builder()
            };
            let client = builder
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .connect_timeout(Duration::from_secs(15))
                .timeout(Duration::from_secs(600))
                .build()
                .map_err(|_| invalid())?;
            let mut request = client.post(self.url.clone()).json(&payload);
            if let Some(key) = &self.key {
                request = request.bearer_auth(key);
            }
            if stopped() {
                return Err(crate::jobs::CANCELLED.into());
            }
            let mut response = request
                .send()
                .await
                .map_err(|_| t!("voice-transfer-assistant-network"))?;
            if !response.status().is_success() {
                return Err(t!(
                    "voice-transfer-assistant-http",
                    status = response.status().as_u16().to_string()
                ));
            }
            if response
                .content_length()
                .is_some_and(|len| len > MAX_RESPONSE as u64)
            {
                return Err(invalid());
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| t!("voice-transfer-assistant-network"))?
            {
                if chunk.len() > MAX_RESPONSE - bytes.len() {
                    return Err(invalid());
                }
                bytes.extend_from_slice(&chunk);
            }
            let answer: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            let finish = answer
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str);
            if finish.is_some_and(|s| s != "stop") {
                return Err(invalid());
            }
            if self.local_server.is_none() && self.cloud.is_none() {
                let prompt_chars: usize = payload["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m["content"].as_str())
                    .map(|s| s.chars().count())
                    .sum();
                if answer
                    .pointer("/usage/prompt_tokens")
                    .and_then(Value::as_u64)
                    .is_some_and(|read| read < (prompt_chars / 6) as u64)
                {
                    return Err(invalid());
                }
            }
            let content = answer
                .pointer("/choices/0/message/content")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            let text = dub_llm::without_thinking(content);
            let text = text.trim();
            let text = text
                .strip_prefix("```json")
                .or_else(|| text.strip_prefix("```"))
                .and_then(|s| s.strip_suffix("```"))
                .unwrap_or(text)
                .trim();
            if stopped() {
                return Err(crate::jobs::CANCELLED.into());
            }
            serde_json::from_str(text).map_err(|_| invalid())
        };
        tokio::select! {
            biased;
            _ = cancel => Err(crate::jobs::CANCELLED.into()),
            result = send => result,
        }
    }
}

#[cfg(test)]
mod tests;
