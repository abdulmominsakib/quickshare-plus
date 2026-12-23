//! The Windows share target: QuickShare+ in Explorer's "Share with" menu and the share sheet.
//!
//! Windows starts a new process for every share and passes the data through an activation object,
//! not the command line. That process only collects the data, saves it as a handoff file and
//! starts the app again with the file's id, so the single-instance plugin can route it to a
//! running instance like any other launch.

use std::path::{Path, PathBuf};

use windows::core::{Interface, HSTRING};
use windows::ApplicationModel::Activation::{ActivationKind, ShareTargetActivatedEventArgs};
use windows::ApplicationModel::AppInstance;
use windows::ApplicationModel::DataTransfer::{DataPackageView, StandardDataFormats};
use windows::Storage::{IStorageItem, NameCollisionOption, StorageFile, StorageFolder};
use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

use crate::state::ShareHandoff;

/// Carries only an id, never a path, so a crafted launch can't point the app at other files.
const HANDOFF_ARG: &str = "--share-handoff=";

fn handoff_dir() -> PathBuf {
    std::env::temp_dir().join("QuickSharePlusHandoff")
}

/// If Windows started this process to share something, hand that over to a normal launch of the
/// app. Returns whether it did, in which case this process has nothing left to do.
pub fn relay_share_activation() -> bool {
    // The relaunched app must never relay again, whatever Windows reports for it.
    if std::env::args().any(|a| a.starts_with(HANDOFF_ARG)) {
        return false;
    }
    let Ok(args) = AppInstance::GetActivatedEventArgs() else {
        return false;
    };
    if args.Kind() != Ok(ActivationKind::ShareTarget) {
        return false;
    }
    let operation = match args
        .cast::<ShareTargetActivatedEventArgs>()
        .and_then(|args| args.ShareOperation())
    {
        Ok(operation) => operation,
        Err(e) => {
            tracing::error!("could not open the share: {e}");
            return true;
        }
    };
    let relayed = operation
        .Data()
        .map_err(|e| e.to_string())
        .and_then(|data| read_share(&data))
        .and_then(|handoff| relaunch_with(&handoff));
    let reported = match relayed {
        Ok(()) => operation.ReportCompleted(),
        Err(e) => {
            tracing::error!("share failed: {e}");
            operation.ReportError(&HSTRING::from(format!("QuickShare+ couldn't share this: {e}")))
        }
    };
    if let Err(e) = reported {
        tracing::warn!("could not report the share result: {e}");
    }
    true
}

/// Files win over a link, and a link over text: apps add the others as captions or fallbacks.
fn read_share(data: &DataPackageView) -> Result<ShareHandoff, String> {
    let has = |format: windows::core::Result<HSTRING>| {
        format.and_then(|f| data.Contains(&f)).unwrap_or(false)
    };
    let mut handoff = ShareHandoff::default();
    if has(StandardDataFormats::StorageItems()) {
        let items = data
            .GetStorageItemsAsync()
            .and_then(|op| op.join())
            .map_err(|e| e.to_string())?;
        for item in items {
            handoff.files.push(item_path(&item).map_err(|e| e.to_string())?);
        }
    } else if has(StandardDataFormats::WebLink()) {
        let link = data
            .GetWebLinkAsync()
            .and_then(|op| op.join())
            .and_then(|uri| uri.AbsoluteUri())
            .map_err(|e| e.to_string())?;
        handoff.text = Some(link.to_string());
    } else if has(StandardDataFormats::Text()) {
        let text = data
            .GetTextAsync()
            .and_then(|op| op.join())
            .map_err(|e| e.to_string())?;
        handoff.text = Some(text.to_string());
    }
    let has_text = handoff.text.as_ref().is_some_and(|t| !t.trim().is_empty());
    if handoff.files.is_empty() && !has_text {
        return Err("there is nothing to send".into());
    }
    Ok(handoff)
}

fn item_path(item: &IStorageItem) -> windows::core::Result<String> {
    let path = item.Path()?;
    if !path.is_empty() {
        return Ok(path.to_string());
    }
    // The file only exists inside the sharing app (a mail attachment, say): save a copy to send.
    let dir = handoff_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir)?;
    let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(dir.as_path()))?.join()?;
    let copy = item
        .cast::<StorageFile>()?
        .CopyOverload(&folder, &item.Name()?, NameCollisionOption::GenerateUniqueName)?
        .join()?;
    Ok(copy.Path()?.to_string())
}

fn relaunch_with(handoff: &ShareHandoff) -> Result<(), String> {
    let id = write_handoff(&handoff_dir(), handoff).map_err(|e| e.to_string())?;
    // Windows lets this process open windows in front; pass that on to the app.
    // SAFETY: no pointers involved.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    std::env::current_exe()
        .and_then(|exe| {
            std::process::Command::new(exe)
                .arg(format!("{HANDOFF_ARG}{id}"))
                .spawn()
        })
        .map(drop)
        .map_err(|e| e.to_string())
}

fn write_handoff(dir: &Path, handoff: &ShareHandoff) -> std::io::Result<uuid::Uuid> {
    std::fs::create_dir_all(dir)?;
    let id = uuid::Uuid::new_v4();
    let json = serde_json::to_vec(handoff)?;
    std::fs::write(dir.join(format!("handoff-{id}.json")), json)?;
    Ok(id)
}

/// The share named by a `--share-handoff=<id>` argument. Its file is read once, then deleted.
pub fn take_handoff_arg(arg: &str) -> Option<ShareHandoff> {
    let id = uuid::Uuid::parse_str(arg.strip_prefix(HANDOFF_ARG)?).ok()?;
    let path = handoff_dir().join(format!("handoff-{id}.json"));
    crate::consume_handoff_file(path.to_str()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_reaches_the_app_through_its_arguments_once() {
        let shared = ShareHandoff {
            files: vec![r"C:\Users\me\My | Photo é.jpg".into()],
            text: Some("two\nlines \"quoted\"".into()),
        };
        let id = write_handoff(&handoff_dir(), &shared).unwrap();
        let args = vec!["app.exe".to_string(), format!("{HANDOFF_ARG}{id}")];
        let got = crate::parse_cli_share_args(&args).expect("handoff is read");
        assert_eq!(got.files, shared.files);
        assert_eq!(got.text, shared.text);
        assert!(crate::parse_cli_share_args(&args).is_none());
    }

    #[test]
    fn only_ids_are_accepted() {
        for arg in ["", r"..\..\notes", r"\\host\share\handoff.json", "C:/notes.json"] {
            assert!(take_handoff_arg(&format!("{HANDOFF_ARG}{arg}")).is_none());
        }
    }

    #[test]
    fn a_normal_launch_is_not_a_share() {
        assert!(!relay_share_activation());
    }

    #[test]
    fn the_share_menu_logo_is_installed_next_to_the_executable() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.windows.conf.json")).unwrap();
        let installed: Vec<_> = conf["bundle"]["resources"]
            .as_object()
            .unwrap()
            .values()
            .map(|path| path.as_str().unwrap())
            .collect();
        assert!(installed.contains(&"Assets/Logo.png"));
        assert!(installed.contains(&"share-target/Assets/Logo.png"));
    }

    #[test]
    fn both_packages_accept_the_formats_we_read() {
        for manifest in [
            include_str!("../windows/AppxManifest.xml"),
            include_str!("../windows/share-target/AppxManifest.xml"),
        ] {
            assert!(manifest.contains("windows.shareTarget"));
            for format in ["StorageItems", "Uri", "Text"] {
                assert!(manifest.contains(&format!("<uap:DataFormat>{format}</uap:DataFormat>")));
            }
        }
    }
}
