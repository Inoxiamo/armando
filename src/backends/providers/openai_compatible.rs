use crate::backends::ImageAttachment;
use crate::config::Config;
use anyhow::{anyhow, Result};
use serde_json::json;

const DEFAULT_BASE_URL: &str = "http://127.0.0.1:1234/v1";

pub async fn query(prompt: &str, images: &[ImageAttachment], config: &Config) -> Result<String> {
    let provider = config
        .openai_compatible
        .as_ref()
        .ok_or_else(|| anyhow!("OpenAI-compatible config section not found."))?;
    query_at(
        &completion_url(&provider.base_url),
        prompt,
        images,
        &provider.api_key,
        &provider.model,
    )
    .await
}

pub(crate) async fn query_at(
    url: &str,
    prompt: &str,
    images: &[ImageAttachment],
    api_key: &str,
    model: &str,
) -> Result<String> {
    if model.trim().is_empty() {
        return Err(anyhow!("OpenAI-compatible model is missing."));
    }

    let mut content = vec![json!({"type": "text", "text": prompt})];
    for image in images {
        content.push(json!({
            "type": "image_url",
            "image_url": {"url": format!("data:{};base64,{}", image.mime_type, image.data_base64)}
        }));
    }
    let payload = json!({
        "model": model,
        "messages": [{"role": "user", "content": content}]
    });
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()?;
    let mut request = client.post(url).json(&payload);
    if !api_key.trim().is_empty() {
        request = request.bearer_auth(api_key);
    }
    let response = request.send().await?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "OpenAI-compatible API error (HTTP {status}): {}",
            error_message(&body)
        ));
    }
    let result: serde_json::Value = response.json().await?;
    result["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_string)
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| anyhow!("Unexpected OpenAI-compatible response structure"))
}

pub async fn embed_with_model(
    text: &str,
    config: &Config,
    model_override: Option<&str>,
) -> Result<Vec<f32>> {
    let provider = config
        .openai_compatible
        .as_ref()
        .ok_or_else(|| anyhow!("OpenAI-compatible config section not found."))?;
    let model = model_override
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(&provider.embedding_model);
    let payload = json!({"model": model, "input": text});
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()?;
    let mut request = client
        .post(format!(
            "{}/embeddings",
            provider.base_url.trim_end_matches('/')
        ))
        .json(&payload);
    if !provider.api_key.trim().is_empty() {
        request = request.bearer_auth(&provider.api_key);
    }
    let response = request.send().await?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "OpenAI-compatible embeddings error (HTTP {status}): {}",
            error_message(&body)
        ));
    }
    let result: serde_json::Value = response.json().await?;
    let embedding = result["data"][0]["embedding"]
        .as_array()
        .ok_or_else(|| anyhow!("Unexpected OpenAI-compatible embeddings response structure"))?
        .iter()
        .filter_map(|value| value.as_f64())
        .map(|value| value as f32)
        .collect::<Vec<_>>();
    if embedding.is_empty() {
        return Err(anyhow!("OpenAI-compatible embeddings response was empty"));
    }
    Ok(embedding)
}

pub fn base_url_or_default(base_url: &str) -> &str {
    if base_url.trim().is_empty() {
        DEFAULT_BASE_URL
    } else {
        base_url.trim()
    }
}

fn completion_url(base_url: &str) -> String {
    format!(
        "{}/chat/completions",
        base_url_or_default(base_url).trim_end_matches('/')
    )
}

fn error_message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| value["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| body.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_base_url_uses_local_default() {
        assert_eq!(base_url_or_default(""), DEFAULT_BASE_URL);
    }

    #[test]
    fn completion_url_does_not_duplicate_slashes() {
        assert_eq!(
            completion_url("http://localhost:1234/v1/"),
            "http://localhost:1234/v1/chat/completions"
        );
    }
}
