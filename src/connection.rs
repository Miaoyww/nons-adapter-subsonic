use crate::client::{ping_credentials, Credentials};
use crate::{Error, Host, Result, SOURCE};
use serde_json::{json, Value};

const FORM_KEY: &str = "server";

pub fn call(host: &impl Host, request: &Value) -> Result<Value> {
    match request["operation"].as_str() {
        Some("begin") => Ok(form()),
        Some("submit") => submit(host, request),
        Some("poll") => Err(Error::new("unsupported", "connection.poll")),
        _ => Err(Error::new("invalidData", "connection.operation")),
    }
}

pub fn account(host: &impl Host, request: &Value) -> Result<Value> {
    match request["operation"].as_str() {
        Some("profile") => match Credentials::load(host) {
            Ok(credentials) => Ok(json!({
                "type":"profile",
                "data":account_record(&credentials)
            })),
            Err(error) if error.code == "unauthenticated" => Ok(json!({
                "type":"profile",
                "data":null
            })),
            Err(error) => Err(error),
        },
        _ => Err(Error::new("unsupported", "account.operation")),
    }
}

fn form() -> Value {
    json!({
        "type":"form",
        "data":{
            "key":FORM_KEY,
            "title":"连接 Subsonic 服务器",
            "description":"填写服务器根地址和账号。支持 Subsonic、Navidrome、OpenSubsonic 等兼容服务。",
            "submitLabel":"连接",
            "fields":[
                {
                    "id":"serverUrl",
                    "label":"服务器地址",
                    "kind":"url",
                    "required":true,
                    "placeholder":"http://nas.local:4533",
                    "options":[]
                },
                {
                    "id":"username",
                    "label":"用户名",
                    "kind":"text",
                    "required":true,
                    "placeholder":"",
                    "options":[]
                },
                {
                    "id":"password",
                    "label":"密码",
                    "kind":"password",
                    "required":true,
                    "placeholder":"",
                    "options":[]
                }
            ]
        }
    })
}

fn submit(host: &impl Host, request: &Value) -> Result<Value> {
    if request["key"].as_str() != Some(FORM_KEY) {
        return Err(Error::new("staleContext", "connection.key"));
    }
    let values = request["values"]
        .as_object()
        .ok_or_else(|| Error::new("invalidData", "connection.values"))?;
    let text = |name: &str| values.get(name).and_then(Value::as_str).unwrap_or_default();
    let credentials = Credentials::new(text("serverUrl"), text("username"), text("password"))?;
    if let Err(error) = ping_credentials(host, &credentials) {
        host.diagnostic(&error.stage, &error.class, &error.code);
        return Ok(json!({
            "type":"progress",
            "data":{"code":801,"message":"连接失败，请检查服务器地址和账号密码。"}
        }));
    }
    host.credential_publish(
        &account_record(&credentials).to_string(),
        &credentials.encode()?,
    )?;
    Ok(json!({
        "type":"progress",
        "data":{"code":803,"message":"连接成功"}
    }))
}

pub(crate) fn account_record(credentials: &Credentials) -> Value {
    json!({
        "reference":{
            "source":SOURCE,
            "id":credentials.account_id()
        },
        "displayName":credentials.display_name(),
        "avatar":{
            "original":"",
            "small":"",
            "normal":"",
            "large":"",
            "exlarge":""
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::MockHost;
    use serde_json::json;

    #[test]
    fn connection_form_uses_credentials_only_after_server_ping() {
        let host = MockHost::new();
        let begin = call(&host, &json!({"operation":"begin","method":"password"})).unwrap();
        assert_eq!(begin["type"], "form");
        assert_eq!(begin["data"]["fields"].as_array().unwrap().len(), 3);
        let result = call(
            &host,
            &json!({
                "operation":"submit",
                "key":"server",
                "values":{
                    "serverUrl":"http://nas.local:4533",
                    "username":"listener",
                    "password":"secret"
                }
            }),
        )
        .unwrap();
        let typed: nons_music_adapter_sdk::connection::ConnectionPresentation =
            serde_json::from_value(result.clone()).unwrap();
        typed.validate().unwrap();
        assert_eq!(result["data"]["code"], 803);
        let published = host.published.borrow();
        let (metadata, credential) = published.as_ref().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(metadata).unwrap()["reference"]["source"],
            SOURCE
        );
        let credentials: Credentials = serde_json::from_slice(credential).unwrap();
        assert_eq!(credentials.username, "listener");
        let urls = host.urls.borrow();
        assert_eq!(urls.len(), 1);
        assert!(urls[0].contains("/rest/ping?"));
        assert!(!urls[0].contains("secret"));
    }
}
