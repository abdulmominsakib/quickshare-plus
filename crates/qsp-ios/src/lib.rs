//! C interface to `qsp-core` for the native iOS app. The contract is in `include/qsp_ios.h`.
//!
//! The app does discovery with Apple's Bonjour API and reports devices here, so no multicast
//! entitlement is needed.
#![allow(clippy::missing_safety_doc)]

use std::collections::HashSet;
use std::ffi::{c_char, c_void, CStr, CString};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use qsp_core::{
    DeviceType, ManagerConfig, QuickShareManager, ReceiveRules, TextKind, VisibilityMode,
};
use serde::Deserialize;
use tokio::runtime::Runtime;
use tokio::sync::broadcast::error::RecvError;

pub type EventCallback = extern "C" fn(json: *const c_char, context: *mut c_void);

pub struct QspEngine {
    runtime: Runtime,
    manager: QuickShareManager,
}

/// Settings the user can change while the engine runs.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Options {
    device_name: String,
    visibility: VisibilityMode,
    trusted_fingerprints: HashSet<String>,
    auto_accept_trusted: bool,
    auto_accept_qr: bool,
    sort_by_type: bool,
    trusted_device_folders: bool,
}

/// The app keeps `context` alive until `qsp_stop` returns and accepts calls from any thread.
struct EventSink {
    callback: EventCallback,
    context: *mut c_void,
}
unsafe impl Send for EventSink {}

impl EventSink {
    fn emit(&self, json: String) {
        if let Ok(json) = CString::new(json) {
            (self.callback)(json.as_ptr(), self.context);
        }
    }
}

unsafe fn text(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    CStr::from_ptr(ptr).to_string_lossy().into_owned()
}

fn owned(text: impl Into<Vec<u8>>) -> *mut c_char {
    CString::new(text).unwrap_or_default().into_raw()
}

fn message(result: Result<(), String>) -> *mut c_char {
    match result {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => owned(e),
    }
}

#[no_mangle]
pub unsafe extern "C" fn qsp_start(
    device_name: *const c_char,
    download_dir: *const c_char,
    is_tablet: bool,
    callback: EventCallback,
    context: *mut c_void,
    error: *mut *mut c_char,
) -> *mut QspEngine {
    let config = ManagerConfig {
        device_name: text(device_name),
        download_dir: PathBuf::from(text(download_dir)),
        device_type: if is_tablet {
            DeviceType::Tablet
        } else {
            DeviceType::Phone
        },
        external_discovery: true,
        ..Default::default()
    };
    match start(config, EventSink { callback, context }) {
        Ok(engine) => Box::into_raw(Box::new(engine)),
        Err(e) => {
            if !error.is_null() {
                *error = owned(e);
            }
            std::ptr::null_mut()
        }
    }
}

fn start(config: ManagerConfig, sink: EventSink) -> Result<QspEngine, String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let manager = runtime
        .block_on(QuickShareManager::start(config))
        .map_err(|e| e.user_message())?;
    let mut events = manager.subscribe();
    runtime.spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    if let Ok(json) = serde_json::to_string(&event) {
                        sink.emit(json);
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
    });
    Ok(QspEngine { runtime, manager })
}

#[no_mangle]
pub unsafe extern "C" fn qsp_stop(engine: *mut QspEngine) {
    if engine.is_null() {
        return;
    }
    let QspEngine { runtime, manager } = *Box::from_raw(engine);
    manager.shutdown();
    // Waits for a callback that is running right now, so `context` can be released afterwards.
    runtime.shutdown_timeout(Duration::from_secs(2));
}

#[no_mangle]
pub unsafe extern "C" fn qsp_string_free(string: *mut c_char) {
    if !string.is_null() {
        drop(CString::from_raw(string));
    }
}

#[no_mangle]
pub unsafe extern "C" fn qsp_configure(
    engine: *const QspEngine,
    options: *const c_char,
) -> *mut c_char {
    let manager = &(*engine).manager;
    message(
        serde_json::from_str::<Options>(&text(options))
            .map_err(|e| e.to_string())
            .and_then(|o| {
                manager.set_trust_policy(
                    o.trusted_fingerprints,
                    o.auto_accept_trusted,
                    o.auto_accept_qr,
                );
                manager.set_receive_rules(ReceiveRules {
                    sort_by_type: o.sort_by_type,
                    trusted_device_folders: o.trusted_device_folders,
                });
                manager
                    .set_visibility(o.visibility)
                    .and_then(|()| manager.set_device_name(o.device_name))
                    .map_err(|e| e.user_message())
            }),
    )
}

#[no_mangle]
pub unsafe extern "C" fn qsp_advertisement(engine: *const QspEngine) -> *mut c_char {
    (*engine)
        .manager
        .advertisement()
        .and_then(|ad| serde_json::to_string(&ad).ok())
        .map_or(std::ptr::null_mut(), owned)
}

#[no_mangle]
pub unsafe extern "C" fn qsp_device_found(
    engine: *const QspEngine,
    instance_name: *const c_char,
    txt_n: *const c_char,
    addresses: *const c_char,
) {
    let addresses: Vec<SocketAddr> = serde_json::from_str::<Vec<String>>(&text(addresses))
        .unwrap_or_default()
        .iter()
        .filter_map(|a| a.parse().ok())
        .collect();
    let txt_n = (!txt_n.is_null()).then(|| text(txt_n));
    (*engine)
        .manager
        .external_device_found(&text(instance_name), txt_n.as_deref(), addresses);
}

#[no_mangle]
pub unsafe extern "C" fn qsp_device_lost(engine: *const QspEngine, instance_name: *const c_char) {
    (*engine).manager.external_device_lost(&text(instance_name));
}

#[no_mangle]
pub unsafe extern "C" fn qsp_send_files(
    engine: *const QspEngine,
    transfer_id: *const c_char,
    device_id: *const c_char,
    paths: *const c_char,
) -> *mut c_char {
    let paths: Vec<PathBuf> = serde_json::from_str(&text(paths)).unwrap_or_default();
    let engine = &*engine;
    message(
        engine
            .runtime
            .block_on(
                engine
                    .manager
                    .send_files(text(transfer_id), &text(device_id), paths),
            )
            .map_err(|e| e.user_message()),
    )
}

#[no_mangle]
pub unsafe extern "C" fn qsp_send_text(
    engine: *const QspEngine,
    transfer_id: *const c_char,
    device_id: *const c_char,
    content: *const c_char,
    is_link: bool,
) -> *mut c_char {
    let engine = &*engine;
    let kind = if is_link {
        TextKind::Url
    } else {
        TextKind::Plain
    };
    message(
        engine
            .runtime
            .block_on(engine.manager.send_text(
                text(transfer_id),
                &text(device_id),
                text(content),
                kind,
            ))
            .map_err(|e| e.user_message()),
    )
}

#[no_mangle]
pub unsafe extern "C" fn qsp_use_scanned_qr(
    engine: *const QspEngine,
    url: *const c_char,
) -> *mut c_char {
    message(
        (*engine)
            .manager
            .pair_receive_qr(&text(url))
            .map(|_| ())
            .map_err(|e| e.user_message()),
    )
}

#[no_mangle]
pub unsafe extern "C" fn qsp_respond(
    engine: *const QspEngine,
    transfer_id: *const c_char,
    accept: bool,
) {
    let engine = &*engine;
    let _ = engine
        .runtime
        .block_on(engine.manager.respond_consent(&text(transfer_id), accept));
}

#[no_mangle]
pub unsafe extern "C" fn qsp_cancel_send(engine: *const QspEngine, transfer_id: *const c_char) {
    let engine = &*engine;
    let _ = engine
        .runtime
        .block_on(engine.manager.cancel_outbound(&text(transfer_id)));
}

#[no_mangle]
pub unsafe extern "C" fn qsp_create_send_qr(engine: *const QspEngine) -> *mut c_char {
    owned((*engine).manager.generate_send_qr().qr_url)
}

#[no_mangle]
pub unsafe extern "C" fn qsp_clear_send_qr(engine: *const QspEngine) {
    (*engine).manager.clear_send_qr();
}

#[no_mangle]
pub unsafe extern "C" fn qsp_clear_scanned_qr(engine: *const QspEngine) {
    let _ = (*engine).manager.clear_receive_qr();
}
