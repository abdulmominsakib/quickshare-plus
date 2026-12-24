//! Drives two engines through the C interface, the way the Swift app does.
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use qsp_ios::*;
use serde_json::Value;

extern "C" fn on_event(json: *const c_char, context: *mut c_void) {
    let tx = unsafe { &*(context as *const Sender<Value>) };
    let text = unsafe { CStr::from_ptr(json) }.to_str().unwrap();
    let _ = tx.send(serde_json::from_str(text).unwrap());
}

fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn take(s: *mut c_char) -> Option<String> {
    if s.is_null() {
        return None;
    }
    let out = unsafe { CStr::from_ptr(s) }.to_str().unwrap().to_string();
    unsafe { qsp_string_free(s) };
    Some(out)
}

struct Phone {
    engine: *mut QspEngine,
    events: Receiver<Value>,
    context: *mut Sender<Value>,
    dir: PathBuf,
}

impl Phone {
    fn start(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("qsp-ios-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, events) = channel();
        let context = Box::into_raw(Box::new(tx));
        let mut error = null_mut();
        let engine = unsafe {
            qsp_start(
                c(name).as_ptr(),
                c(dir.to_str().unwrap()).as_ptr(),
                false,
                on_event,
                context.cast(),
                &mut error,
            )
        };
        assert!(!engine.is_null(), "{:?}", take(error));
        Self { engine, events, context, dir }
    }

    fn advertisement(&self) -> Value {
        serde_json::from_str(&take(unsafe { qsp_advertisement(self.engine) }).unwrap()).unwrap()
    }

    /// Hands `other`'s Bonjour record to this engine.
    fn sees(&self, other: &Phone) {
        let ad = other.advertisement();
        let addresses = format!("[\"127.0.0.1:{}\"]", ad["port"]);
        unsafe {
            qsp_device_found(
                self.engine,
                c(ad["instanceName"].as_str().unwrap()).as_ptr(),
                c(ad["txtN"].as_str().unwrap()).as_ptr(),
                c(&addresses).as_ptr(),
            )
        }
    }

    fn wait(&self, kind: &str) -> Value {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let ev = self.events.recv_timeout(left).unwrap_or_else(|_| panic!("no {kind}"));
            assert!(kind == "transfer_failed" || ev["type"] != "transfer_failed", "{ev}");
            if ev["type"] == kind {
                return ev;
            }
        }
    }

    fn configure(&self, change: Value) {
        let mut options = serde_json::json!({
            "deviceName": "Receiver", "visibility": "everyone", "trustedFingerprints": [],
            "autoAcceptTrusted": true, "autoAcceptQr": true,
            "sortByType": false, "trustedDeviceFolders": false,
        });
        options.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        let options = c(&options.to_string());
        assert_eq!(take(unsafe { qsp_configure(self.engine, options.as_ptr()) }), None);
    }

    fn send(&self, id: &str, device: &str, file: &Path) -> Option<String> {
        let paths = serde_json::to_string(&[file]).unwrap();
        take(unsafe {
            qsp_send_files(self.engine, c(id).as_ptr(), c(device).as_ptr(), c(&paths).as_ptr())
        })
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        unsafe {
            qsp_stop(self.engine);
            drop(Box::from_raw(self.context));
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn sends_a_file_after_both_sides_see_the_same_pin() {
    let (tx, rx) = (Phone::start("Sender"), Phone::start("Receiver"));
    let file = tx.dir.join("photo.jpg");
    std::fs::write(&file, vec![7u8; 3_000_000]).unwrap();

    tx.sees(&tx); // A phone must not list itself.
    tx.sees(&rx);
    let device = tx.wait("device_found")["device"].clone();
    assert_eq!(device["name"], "Receiver");
    assert_eq!(device["deviceType"], "phone");

    assert_eq!(tx.send("t1", device["id"].as_str().unwrap(), &file), None);
    let request = rx.wait("incoming_request")["request"].clone();
    assert_eq!(request["files"][0]["name"], "photo.jpg");
    assert_eq!(request["pinCode"], tx.wait("outbound_connected")["pin_code"]);
    unsafe { qsp_respond(rx.engine, c(request["transferId"].as_str().unwrap()).as_ptr(), true) };

    rx.wait("transfer_completed");
    tx.wait("transfer_completed");
    assert_eq!(std::fs::read(rx.dir.join("photo.jpg")).unwrap(), vec![7u8; 3_000_000]);
}

#[test]
fn scanning_the_senders_code_pairs_without_a_prompt() {
    let (tx, rx) = (Phone::start("Sender"), Phone::start("Receiver"));
    let file = tx.dir.join("a.txt");
    std::fs::write(&file, b"hi").unwrap();

    let url = take(unsafe { qsp_create_send_qr(tx.engine) }).unwrap();
    assert_eq!(take(unsafe { qsp_use_scanned_qr(rx.engine, c(&url).as_ptr()) }), None);
    tx.sees(&rx);
    let device = tx.wait("device_found")["device"].clone();
    assert_eq!(device["qrPaired"], true);

    assert_eq!(tx.send("t2", device["id"].as_str().unwrap(), &file), None);
    rx.wait("transfer_completed");
    assert_eq!(std::fs::read(rx.dir.join("a.txt")).unwrap(), b"hi");
}

#[test]
fn problems_come_back_as_messages() {
    let phone = Phone::start("Phone");
    let bad_qr = unsafe { qsp_use_scanned_qr(phone.engine, c("https://example.com").as_ptr()) };
    assert!(take(bad_qr).is_some());
    assert!(phone.send("t3", "nobody", Path::new("/nope")).is_some());
}

#[test]
fn a_lost_device_is_reported_once() {
    let (tx, rx) = (Phone::start("Sender"), Phone::start("Receiver"));
    tx.sees(&rx);
    let id = tx.wait("device_found")["device"]["id"].clone();
    let name = rx.advertisement()["instanceName"].as_str().unwrap().to_string();
    unsafe { qsp_device_lost(tx.engine, c(&name).as_ptr()) };
    assert_eq!(tx.wait("device_lost")["id"], id);
}

#[test]
fn a_trusted_device_skips_the_prompt_and_files_are_sorted() {
    let (tx, rx) = (Phone::start("Sender"), Phone::start("Receiver"));
    let file = tx.dir.join("photo.jpg");
    std::fs::write(&file, b"image").unwrap();
    tx.sees(&rx);
    let id = tx.wait("device_found")["device"]["id"].as_str().unwrap().to_string();

    assert_eq!(tx.send("first", &id, &file), None);
    let request = rx.wait("incoming_request")["request"].clone();
    assert_eq!(request["trusted"], false);
    let fingerprint = request["peerFingerprint"].as_str().unwrap();
    assert!(fingerprint.starts_with("dev:"), "{fingerprint}");
    unsafe { qsp_respond(rx.engine, c(request["transferId"].as_str().unwrap()).as_ptr(), true) };
    rx.wait("transfer_completed");
    tx.wait("transfer_completed");

    rx.configure(serde_json::json!({ "trustedFingerprints": [fingerprint], "sortByType": true }));
    assert_eq!(tx.send("second", &id, &file), None);
    let saved = rx.wait("transfer_completed")["completed"]["savedPaths"][0].clone();
    assert!(saved.as_str().unwrap().ends_with("Photos/photo.jpg"), "{saved}");
}

#[test]
fn turning_receiving_off_hides_the_phone_and_a_rename_shows_up() {
    let phone = Phone::start("Phone");
    let before = phone.advertisement();
    phone.configure(serde_json::json!({ "deviceName": "New name" }));
    assert_ne!(phone.advertisement()["txtN"], before["txtN"]);
    phone.configure(serde_json::json!({ "visibility": "paused" }));
    assert_eq!(take(unsafe { qsp_advertisement(phone.engine) }), None);
}

#[test]
fn sends_a_link() {
    let (tx, rx) = (Phone::start("Sender"), Phone::start("Receiver"));
    tx.sees(&rx);
    let id = tx.wait("device_found")["device"]["id"].as_str().unwrap().to_string();
    let url = "https://example.com/a";
    let problem = unsafe {
        qsp_send_text(tx.engine, c("t").as_ptr(), c(&id).as_ptr(), c(url).as_ptr(), true)
    };
    assert_eq!(take(problem), None);
    let request = rx.wait("incoming_request")["request"].clone();
    assert_eq!(request["text"]["kind"], "url");
    unsafe { qsp_respond(rx.engine, c(request["transferId"].as_str().unwrap()).as_ptr(), true) };
    assert_eq!(rx.wait("transfer_completed")["completed"]["textContent"], url);
}
