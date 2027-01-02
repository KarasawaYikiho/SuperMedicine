//! Desktop uses an application-owned SQLite store because its loopback port
//! changes between runs. A normal browser never sends preferences or images.
use super::{Result, theme::Theme, window};
use js_sys::{JSON, Promise};
use serde_json::Value;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{IdbDatabase, IdbTransactionMode};

const ROUTE: &str = "/api/v1/settings/appearance";
const STORE: &str = "preferences";
const KEY: &str = "appearance";

pub(super) async fn read(desktop: bool) -> Result<Theme> {
    let data = if desktop {
        crate::api::request("GET", ROUTE, None).await?
    } else {
        browser(None).await?
    };
    Ok(Theme::restore(&data))
}
pub(super) async fn write(desktop: bool, value: &Theme, previous: &str) -> Result<()> {
    if desktop {
        let delta = value.payload(Some(previous));
        crate::api::request("POST", ROUTE, Some(&delta)).await?;
    } else {
        browser(Some(value.payload(None))).await?;
    }
    Ok(())
}

async fn open() -> Result<IdbDatabase> {
    let factory = window()?.indexed_db()?.ok_or(JsValue::NULL)?;
    let request = factory.open_with_u32("SuperMedicineAppearance", 1)?;
    let opening = request.clone();
    let upgrade = Closure::wrap(Box::new(move || {
        if let Ok(db) = opening.result().and_then(|v| v.dyn_into::<IdbDatabase>()) {
            let _ = db.create_object_store(STORE);
        }
    }) as Box<dyn FnMut()>);
    request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    let ready = Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
        request.set_onblocked(Some(&reject));
    });
    let result = JsFuture::from(ready).await;
    request.set_onupgradeneeded(None);
    request.set_onsuccess(None);
    request.set_onerror(None);
    request.set_onblocked(None);
    result?;
    request.result()?.dyn_into()
}

async fn browser(value: Option<Value>) -> Result<Value> {
    let db = open().await?;
    let mode = if value.is_some() {
        IdbTransactionMode::Readwrite
    } else {
        IdbTransactionMode::Readonly
    };
    let transaction = db.transaction_with_str_and_mode(STORE, mode);
    // Existing transactions finish even after close. Closing here also covers
    // every error path while preparing the request.
    db.close();
    let tx = transaction?;
    let table = tx.object_store(STORE)?;
    let request = match &value {
        None => table.get(&KEY.into())?,
        Some(theme) => table.put_with_key(&JSON::parse(&theme.to_string())?, &KEY.into())?,
    };
    let complete = Promise::new(&mut |resolve, reject| {
        tx.set_oncomplete(Some(&resolve));
        tx.set_onabort(Some(&reject));
        tx.set_onerror(Some(&reject));
    });
    JsFuture::from(complete).await?;
    let data = request.result()?;
    if value.is_some() || data.is_null() || data.is_undefined() {
        return Ok(Value::Null);
    }
    let encoded = JSON::stringify(&data)?.as_string().ok_or(JsValue::NULL)?;
    serde_json::from_str(&encoded).map_err(|_| JsValue::NULL)
}
