use crate::{Adapter, Error, Host, Response, Result as AdapterResult};
use std::cell::RefCell;

wit_bindgen::generate!({
    path: ["interfaces/host.wit", "interfaces/plugin.wit", "interfaces/wasi-clocks", "interfaces/wasi-random"],
    inline: "package nons:subsonic; world adapter { import nons:host/transport@1.1.0; import nons:plugin/host@1.0.0; import wasi:clocks/wall-clock@0.2.0; import wasi:random/random@0.2.0; export initialize: func() -> result<_, string>; export shutdown: func() -> result<_, string>; export call: func(method: string, args: string) -> result<string, string>; }",
    world: "nons:subsonic/adapter",
    generate_all,
});

struct Component;
struct Transport;
thread_local! { static ADAPTER: RefCell<Adapter> = RefCell::new(Adapter); }
use nons::host::transport;

impl Host for Transport {
    fn http(
        &self,
        method: &str,
        url: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        follow_redirects: bool,
        timeout_ms: u32,
    ) -> AdapterResult<Response> {
        let response = transport::http_request(&transport::Request {
            url: url.into(),
            method: method.into(),
            headers: headers
                .into_iter()
                .map(|(name, value)| transport::Header { name, value })
                .collect(),
            body,
            follow_redirects,
            timeout_ms,
        })
        .map_err(|error| Error::host(&error, "host.http"))?;
        Ok(Response {
            status: response.status,
            body: response.body,
            url: response.url,
        })
    }

    fn random(&self, len: usize) -> AdapterResult<Vec<u8>> {
        Ok(wasi::random::random::get_random_bytes(len as u64))
    }

    fn credential_read(&self) -> AdapterResult<Vec<u8>> {
        transport::credential_read().map_err(|error| Error::host(&error, "host.credential-read"))
    }

    fn credential_publish(&self, metadata: &str, data: &[u8]) -> AdapterResult<()> {
        transport::credential_publish(metadata, data)
            .map_err(|error| Error::host(&error, "host.credential-publish"))
    }

    fn diagnostic(&self, stage: &str, class: &str, code: &str) {
        let _ = nons::plugin::host::call(
            "diagnostic.report",
            &serde_json::json!({"stage":stage,"class":class,"code":code}).to_string(),
        );
    }
}

impl Guest for Component {
    fn initialize() -> std::result::Result<(), String> {
        Ok(())
    }

    fn shutdown() -> std::result::Result<(), String> {
        Ok(())
    }

    fn call(method: String, args: String) -> std::result::Result<String, String> {
        Ok(ADAPTER.with(|adapter| adapter.borrow().call(&Transport, &method, &args)))
    }
}

export!(Component);
