//! Web requests.

use std::{io::Read, sync::LazyLock, time::Duration};

use anyhow::{Context, Result};
use serde::{de::DeserializeOwned, Serialize};
use ureq::{
    tls::{RootCerts, TlsConfig, TlsProvider},
    Agent,
};

use crate::{
    app::{PROJECT_NAME, VERSION},
    log,
};

const TIMEOUT: Duration = Duration::from_secs(30);

fn agent(overall_timeout: Option<Duration>) -> Agent {
    // the TLS stack and certificates of Windows itself
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .user_agent(format!("{PROJECT_NAME}/{VERSION}"))
        .timeout_connect(Some(TIMEOUT))
        .timeout_recv_response(Some(TIMEOUT))
        .timeout_global(overall_timeout)
        .build()
        .into()
}

static AGENT: LazyLock<Agent> = LazyLock::new(|| agent(Some(TIMEOUT)));
/// Big files can take longer than any sensible timeout.
static DOWNLOAD_AGENT: LazyLock<Agent> = LazyLock::new(|| agent(None));

pub fn get_text(url: &str) -> Result<String> {
    log!("Http::Get", "GET {url}");
    let mut response = AGENT.get(url).call().with_context(|| format!("Could not get {url}"))?;
    response.body_mut().read_to_string().with_context(|| format!("Could not read {url}"))
}

pub fn get_json<T: DeserializeOwned>(url: &str) -> Result<T> {
    serde_json::from_str(&get_text(url)?).with_context(|| format!("Unexpected response from {url}"))
}

pub fn post_json<T: DeserializeOwned>(url: &str, body: &impl Serialize) -> Result<T> {
    log!("Http::Post", "POST {url}");
    let mut response = AGENT
        .post(url)
        .header("Content-Type", "application/json")
        .send(serde_json::to_string(body)?)
        .with_context(|| format!("Could not post to {url}"))?;
    let text = response.body_mut().read_to_string()?;
    serde_json::from_str(&text).with_context(|| format!("Unexpected response from {url}"))
}

/// Starts a download, to be read as it comes in.
pub fn download(url: &str) -> Result<impl Read> {
    log!("Http::Download", "GET {url}");
    let response = DOWNLOAD_AGENT.get(url).call().with_context(|| format!("Could not download {url}"))?;
    Ok(response.into_body().into_reader())
}

/// The HTTP status, if that is what made a request fail.
pub fn status_code(error: &anyhow::Error) -> Option<u16> {
    match error.downcast_ref::<ureq::Error>() {
        Some(ureq::Error::StatusCode(code)) => Some(*code),
        _ => None,
    }
}

pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
