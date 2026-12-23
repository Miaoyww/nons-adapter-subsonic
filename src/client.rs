use crate::{Error, Host, Response, Result};
use md5::{Digest as _, Md5};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use url::Url;

const API_VERSION: &str = "1.13.0";
const CLIENT_NAME: &str = "NonsPlayer";
const REQUEST_TIMEOUT_MS: u32 = 15_000;
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub url: String,
    pub username: String,
    pub password: String,
}

impl Credentials {
    pub fn new(base_url: &str, username: &str, password: &str) -> Result<Self> {
        let url = normalize_url(base_url)?;
        let username = username.trim();
        if username.is_empty() || username.len() > 256 {
            return Err(Error::new("invalidData", "credentials.username"));
        }
        if password.len() > 4096 {
            return Err(Error::new("invalidData", "credentials.password"));
        }
        Ok(Self {
            url,
            username: username.into(),
            password: password.into(),
        })
    }

    pub fn account_id(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(self.url.as_bytes());
        hash.update([0]);
        hash.update(self.username.as_bytes());
        hex(&hash.finalize())
    }

    pub fn display_name(&self) -> String {
        let host = Url::parse(&self.url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| self.url.clone());
        format!("{} @ {}", self.username, host)
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|_| Error::new("internal", "credentials.encode"))
    }

    pub fn load(host: &impl Host) -> Result<Self> {
        let bytes = host.credential_read().map_err(|error| error)?;
        if bytes.is_empty() {
            return Err(Error::new("unauthenticated", "credentials.missing"));
        }
        let credentials: Self = serde_json::from_slice(&bytes)
            .map_err(|_| Error::new("invalidData", "credentials.decode"))?;
        Self::new(
            &credentials.url,
            &credentials.username,
            &credentials.password,
        )
    }
}

pub struct Client<'a, H: Host> {
    host: &'a H,
    credentials: &'a Credentials,
}

impl<'a, H: Host> Client<'a, H> {
    pub fn new(host: &'a H, credentials: &'a Credentials) -> Self {
        Self { host, credentials }
    }

    pub fn get(&self, endpoint: &str, params: &[(&str, String)]) -> Result<Value> {
        let url = self.signed_url(endpoint, params, true)?;
        let response = self
            .host
            .http(
                "GET",
                &url,
                Vec::new(),
                Vec::new(),
                true,
                REQUEST_TIMEOUT_MS,
            )
            .map_err(|error| error.with_class("network"))?;
        decode_response(response)
    }

    pub fn signed_url(
        &self,
        endpoint: &str,
        params: &[(&str, String)],
        json_format: bool,
    ) -> Result<String> {
        let salt = hex(&self
            .host
            .random(6)
            .map_err(|error| error.with_class("host"))?);
        let token = hex(&Md5::digest(
            format!("{}{salt}", self.credentials.password).as_bytes(),
        ));
        let url = endpoint_url(
            &self.credentials.url,
            endpoint,
            &self.credentials.username,
            &token,
            &salt,
            params,
            json_format,
        )?;
        Ok(url)
    }

    pub fn stream_url(&self, track_id: &str, max_bitrate: u16) -> Result<String> {
        let salt = hex(&self
            .host
            .random(6)
            .map_err(|error| error.with_class("host"))?);
        let token = hex(&Md5::digest(
            format!("{}{salt}", self.credentials.password).as_bytes(),
        ));
        let format = if max_bitrate == 0 { "raw" } else { "mp3" };
        endpoint_url(
            &self.credentials.url,
            "stream",
            &self.credentials.username,
            &token,
            &salt,
            &[
                ("id", track_id.into()),
                ("format", format.into()),
                ("maxBitRate", max_bitrate.to_string()),
                ("estimateContentLength", "true".into()),
            ],
            true,
        )
    }
}

pub fn ping_credentials<H: Host>(host: &H, credentials: &Credentials) -> Result<Value> {
    Client::new(host, credentials).get("ping", &[])
}

fn normalize_url(input: &str) -> Result<String> {
    let input = input.trim();
    if input.is_empty() || input.len() > 2048 {
        return Err(Error::new("invalidData", "server-url"));
    }
    let mut url = Url::parse(input).map_err(|_| Error::new("invalidData", "server-url"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(Error::new("invalidData", "server-url"));
    }
    let mut path = url.path().trim_end_matches('/').to_owned();
    if path.ends_with("/rest") {
        path.truncate(path.len() - 5);
    }
    url.set_path(if path.is_empty() { "/" } else { &path });
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.to_string().trim_end_matches('/').to_owned())
}

fn endpoint_url(
    base_url: &str,
    endpoint: &str,
    username: &str,
    token: &str,
    salt: &str,
    params: &[(&str, String)],
    json_format: bool,
) -> Result<String> {
    let mut url = Url::parse(base_url).map_err(|_| Error::new("invalidData", "server-url"))?;
    let base = url.path().trim_end_matches('/');
    let mut path = String::with_capacity(base.len() + endpoint.len() + 6);
    path.push_str(base);
    path.push_str("/rest/");
    path.push_str(endpoint);
    url.set_path(&path);
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("u", username);
        query.append_pair("t", token);
        query.append_pair("s", salt);
        query.append_pair("v", API_VERSION);
        query.append_pair("c", CLIENT_NAME);
        if json_format {
            query.append_pair("f", "json");
        }
        for (key, value) in params {
            query.append_pair(key, value);
        }
    }
    Ok(url.into())
}

fn decode_response(response: Response) -> Result<Value> {
    if response.body.len() > MAX_RESPONSE_BYTES {
        return Err(Error::new("invalidData", "response.size"));
    }
    if response.status == 401 {
        return Err(Error::new("unauthenticated", "response.http"));
    }
    if response.status == 403 {
        return Err(Error::new("permissionDenied", "response.http"));
    }
    if response.status == 404 {
        return Err(Error::new("notFound", "response.http"));
    }
    if response.status == 429 {
        return Err(Error::new("rateLimited", "response.http"));
    }
    if !(200..300).contains(&response.status) {
        return Err(Error::new("sourceUnavailable", "response.http"));
    }
    let body: Value = serde_json::from_slice(&response.body)
        .map_err(|_| Error::new("invalidData", "response.json"))?;
    let result = body
        .get("subsonic-response")
        .and_then(Value::as_object)
        .ok_or_else(|| Error::new("invalidData", "response.envelope"))?;
    if result.get("status").and_then(Value::as_str) == Some("ok") {
        return Ok(Value::Object(result.clone()));
    }
    let error = result.get("error");
    let code = error
        .and_then(|value| value.get("code"))
        .and_then(Value::as_i64);
    match code {
        Some(40 | 41 | 42) => Err(Error::new("unauthenticated", "subsonic.auth")),
        Some(50 | 60) => Err(Error::new("permissionDenied", "subsonic.permission")),
        Some(70) => Err(Error::new("notFound", "subsonic.not-found")),
        Some(10) => Err(Error::new("invalidData", "subsonic.request")),
        _ => Err(Error::new("sourceUnavailable", "subsonic.response")),
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(DIGITS[(byte >> 4) as usize] as char);
        output.push(DIGITS[(byte & 15) as usize] as char);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_normalize_base_url_and_redact_account_id_input() {
        let credentials = Credentials::new(
            "  HTTP://nas.local:4533/music/rest/?ignored=1#fragment ",
            "listener",
            "secret",
        )
        .unwrap();
        assert_eq!(credentials.url, "http://nas.local:4533/music");
        assert_eq!(credentials.account_id().len(), 64);
        assert!(!credentials.account_id().contains("listener"));
    }

    #[test]
    fn rejects_userinfo_and_non_http_server_addresses() {
        assert!(Credentials::new("file:///tmp/music", "u", "p").is_err());
        assert!(Credentials::new("http://user:pass@nas/music", "u", "p").is_err());
    }
}
