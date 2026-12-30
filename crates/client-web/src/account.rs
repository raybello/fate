//! The meta store's calls for the page's sign-in (`web/account.js`,
//! FATE-99): the bincode the module's `meta_call` procedure takes, and
//! what its replies say. The page does the HTTP itself (SpacetimeDB's
//! `/v1/identity` and `/v1/database/<db>/call/meta_call`, both with CORS),
//! so the wire format stays in one place: `fate_meta::wire`.

use fate_meta::wire::{Call, Reply, decode, encode};
use fate_meta::{MetaError, RequestId};
use wasm_bindgen::prelude::*;

fn secret(bytes: &[u8]) -> Result<[u8; 16], JsValue> {
    bytes
        .try_into()
        .map_err(|_| JsValue::from_str("a link secret is 16 bytes"))
}

/// `SignIn`: the caller's account, made on first sign-in with `name`.
#[wasm_bindgen]
pub fn account_call_sign_in(name: &str) -> Vec<u8> {
    encode(&Call::SignIn {
        display_name: name.into(),
    })
}

/// `SetDisplayName`; `req` is a decimal request id.
#[wasm_bindgen]
pub fn account_call_set_name(req: &str, name: &str) -> Result<Vec<u8>, JsValue> {
    let req: RequestId = req
        .parse()
        .map_err(|_| JsValue::from_str("a request id is a decimal u128"))?;
    Ok(encode(&Call::SetDisplayName {
        req,
        name: name.into(),
    }))
}

/// `BeginLink` with the page's 16 random bytes.
#[wasm_bindgen]
pub fn account_call_begin_link(bytes: &[u8]) -> Result<Vec<u8>, JsValue> {
    Ok(encode(&Call::BeginLink {
        secret: secret(bytes)?,
    }))
}

/// `FinishLink`: with a provider's id_token it links the provider account;
/// with a fresh anonymous token it attaches this device.
#[wasm_bindgen]
pub fn account_call_finish_link(bytes: &[u8]) -> Result<Vec<u8>, JsValue> {
    Ok(encode(&Call::FinishLink {
        secret: secret(bytes)?,
    }))
}

/// A reply, as JSON: `{"ok":true,"account":{"id":N,"name":"…"}}`,
/// `{"ok":true,"until":ms}`, `{"ok":true}`, or `{"ok":false,"error":"Conflict"}`.
#[wasm_bindgen]
pub fn account_decode_reply(bytes: &[u8]) -> String {
    let quote = |s: &str| format!("{s:?}");
    match decode::<Result<Reply, MetaError>>(bytes) {
        Ok(Ok(Reply::Account(a))) => format!(
            r#"{{"ok":true,"account":{{"id":{},"name":{}}}}}"#,
            a.id,
            quote(&a.display_name)
        ),
        Ok(Ok(Reply::Until(t))) => format!(r#"{{"ok":true,"until":{t}}}"#),
        Ok(Ok(_)) => r#"{"ok":true}"#.into(),
        Ok(Err(e)) => format!(
            r#"{{"ok":false,"error":{}}}"#,
            quote(
                format!("{e:?}")
                    .split(['(', ' '])
                    .next()
                    .unwrap_or("Backend")
            )
        ),
        Err(e) => format!(r#"{{"ok":false,"error":{}}}"#, quote(&e.to_string())),
    }
}
