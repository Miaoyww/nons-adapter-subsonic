//! Subsonic-compatible guest adapter. Network and credential storage belong to the Host.
pub mod catalog;
pub mod client;
pub mod connection;

#[cfg(target_arch = "wasm32")]
mod component;

use serde_json::{json, Value};

pub const SOURCE: &str = "subsonic";
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug)]
pub struct Error {
    pub code: String,
    pub stage: String,
    pub class: String,
    pub retry_after_ms: Option<u64>,
}

impl Error {
    pub fn new(code: &str, stage: &str) -> Self {
        Self {
            code: code.into(),
            stage: stage.into(),
            class: "protocol".into(),
            retry_after_ms: None,
        }
    }

    pub fn retry_after(mut self, delay_ms: u64) -> Self {
        self.retry_after_ms = Some(delay_ms);
        self
    }

    pub fn with_class(mut self, class: &str) -> Self {
        self.class = class.into();
        self
    }

    pub fn host(code: &str, stage: &str) -> Self {
        Self::new(
            match code {
                "cancelled" => "cancelled",
                "timeout" | "deadlineExceeded" => "deadlineExceeded",
                "staleContext" => "staleContext",
                "permissionDenied" => "permissionDenied",
                "unauthenticated" => "unauthenticated",
                "rateLimited" => "rateLimited",
                "invalidData" => "invalidData",
                "network" => "network",
                _ => "sourceUnavailable",
            },
            stage,
        )
    }
}

#[derive(Clone, Debug)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    pub url: String,
}

pub trait Host {
    fn http(
        &self,
        method: &str,
        url: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        follow_redirects: bool,
        timeout_ms: u32,
    ) -> Result<Response>;
    fn random(&self, len: usize) -> Result<Vec<u8>>;
    fn credential_read(&self) -> Result<Vec<u8>>;
    fn credential_publish(&self, metadata: &str, data: &[u8]) -> Result<()>;
    fn diagnostic(&self, stage: &str, class: &str, code: &str);
}

#[derive(Clone, Debug, Default)]
pub struct PlaybackSettings {
    pub max_bitrate: u16,
}

impl PlaybackSettings {
    pub fn from_input(input: &Value) -> Self {
        let max_bitrate = input
            .pointer("/configuration/max-bitrate")
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<u16>().ok())
            .filter(|value| matches!(value, 0 | 96 | 128 | 192 | 256 | 320))
            .unwrap_or(0);
        Self { max_bitrate }
    }
}

#[derive(Default)]
pub struct Adapter;

impl Adapter {
    pub fn call(&self, host: &impl Host, method: &str, args: &str) -> String {
        let result = self
            .dispatch(host, method, args)
            .map(|value| json!({"status":"ok","data":value}).to_string());
        match result {
            Ok(value) => value,
            Err(error) => json!({
                "status":"error",
                "data":{"code":error.code,"retryAfterMs":error.retry_after_ms}
            })
            .to_string(),
        }
    }

    fn dispatch(&self, host: &impl Host, method: &str, args: &str) -> Result<Value> {
        if method == "music.descriptor" {
            let manifest: Value = serde_json::from_str(include_str!("../manifest.json"))
                .map_err(|_| Error::new("invalidData", "descriptor.json"))?;
            return Ok(manifest["descriptor"].clone());
        }
        if method == "runtime:event" {
            return Ok(Value::Null);
        }
        let input: Value = serde_json::from_str(args)
            .map_err(|_| Error::new("invalidData", "transport.args-json"))?;
        if input["session"]["source"] != SOURCE {
            return Err(Error::new("permissionDenied", "transport.source"));
        }
        let request = &input["request"];
        match method {
            "music.prepare-login" => Ok(Value::Null),
            "music.connection" => connection::call(host, request),
            "music.account" => connection::account(host, request),
            "music.read-track" => catalog::read_track(host, request),
            "music.resolve-cover" => catalog::resolve_cover(host, request),
            "music.business" => {
                catalog::business(host, request, PlaybackSettings::from_input(&input))
            }
            "music.resolve-playback" => {
                catalog::resolve_playback(host, request, &PlaybackSettings::from_input(&input))
            }
            _ => Err(Error::new("unsupported", "transport.method")),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashMap};

    pub(crate) struct MockHost {
        pub endpoint: HashMap<String, Value>,
        pub credential: RefCell<Vec<u8>>,
        pub published: RefCell<Option<(String, Vec<u8>)>>,
        pub urls: RefCell<Vec<String>>,
    }

    impl MockHost {
        pub(crate) fn new() -> Self {
            Self {
                endpoint: HashMap::new(),
                credential: RefCell::new(Vec::new()),
                published: RefCell::new(None),
                urls: RefCell::new(Vec::new()),
            }
        }
        pub(crate) fn respond(mut self, endpoint: &str, value: Value) -> Self {
            self.endpoint.insert(endpoint.into(), value);
            self
        }
    }

    impl Host for MockHost {
        fn http(
            &self,
            _: &str,
            url: &str,
            _: Vec<(String, String)>,
            _: Vec<u8>,
            _: bool,
            _: u32,
        ) -> Result<Response> {
            self.urls.borrow_mut().push(url.into());
            let parsed = url::Url::parse(url).unwrap();
            let endpoint = parsed.path().rsplit('/').next().unwrap().to_owned();
            let value =
                self.endpoint.get(&endpoint).cloned().unwrap_or_else(
                    || json!({"subsonic-response":{"status":"ok","version":"1.16.1"}}),
                );
            Ok(Response {
                status: 200,
                body: value.to_string().into_bytes(),
                url: url.into(),
            })
        }
        fn random(&self, len: usize) -> Result<Vec<u8>> {
            Ok((0..len).map(|index| index as u8).collect())
        }
        fn credential_read(&self) -> Result<Vec<u8>> {
            Ok(self.credential.borrow().clone())
        }
        fn credential_publish(&self, metadata: &str, data: &[u8]) -> Result<()> {
            *self.published.borrow_mut() = Some((metadata.into(), data.to_vec()));
            Ok(())
        }
        fn diagnostic(&self, _: &str, _: &str, _: &str) {}
    }

    #[test]
    fn manifest_descriptor_matches_the_host_contract() {
        let manifest: Value = serde_json::from_str(include_str!("../manifest.json")).unwrap();
        let descriptor: nons_music_adapter_sdk::adapter::SourceDescriptor =
            serde_json::from_value(manifest["descriptor"].clone()).unwrap();
        descriptor.validate().unwrap();
        assert_eq!(descriptor.source.as_str(), SOURCE);
    }

    #[test]
    fn runtime_event_tick_is_accepted_without_session_envelope() {
        let host = MockHost::new();
        let reply: Value =
            serde_json::from_str(&Adapter.call(&host, "runtime:event", r#"{"kind":"tick"}"#))
                .unwrap();
        assert_eq!(reply["status"], "ok");
    }
}
