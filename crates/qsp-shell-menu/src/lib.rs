//! "Send with QuickShare+" in the Windows 11 Explorer context menu.
//!
//! The menu only takes commands from COM classes that a package registers, see
//! `src-tauri/windows/AppxManifest.xml` and `src-tauri/windows/share-target/AppxManifest.xml`.
//! Windows loads this library into a helper process (`dllhost.exe`), never into Explorer itself.
//! It only passes the selection on: the app next to it does the rest.
#![cfg(windows)]

use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER,
    HMODULE, S_FALSE,
};
use windows::Win32::System::Com::{
    CoTaskMemFree, IBindCtx, IClassFactory, IClassFactory_Impl,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::UI::Shell::{
    IEnumExplorerCommand, IExplorerCommand, IExplorerCommand_Impl, IShellItemArray, SHStrDupW,
    ECF_DEFAULT, ECS_ENABLED, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
use windows_core::{implement, w, Interface, Ref, Result, BOOL, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};

/// Also in both package manifests.
const CLSID: GUID = GUID::from_u128(0x5e0d1f0c_7c0b_4b57_9d3e_2f6a8c41b7d2);
const APP_EXE: &str = "quickshare-plus.exe";

/// The app, installed in the same folder as this library.
fn app_path() -> Result<PathBuf> {
    let mut module = HMODULE::default();
    let mut buf = [0u16; 1024];
    // SAFETY: the address is inside this library; `buf` outlives the call.
    let len = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(app_path as *const () as *const u16),
            &mut module,
        )?;
        GetModuleFileNameW(Some(module), &mut buf) as usize
    };
    if len == 0 || len == buf.len() {
        return Err(E_FAIL.into());
    }
    Ok(Path::new(&OsString::from_wide(&buf[..len])).with_file_name(APP_EXE))
}

/// Files and folders on disk. Others, like the contents of a phone, have no path to send.
fn selected_paths(items: &IShellItemArray) -> Result<Vec<String>> {
    let mut paths = Vec::new();
    // SAFETY: plain COM calls; the returned string is freed after copying it.
    unsafe {
        for i in 0..items.GetCount()? {
            if let Ok(path) = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH) {
                paths.push(String::from_utf16_lossy(path.as_wide()));
                CoTaskMemFree(Some(path.0 as *const c_void));
            }
        }
    }
    Ok(paths)
}

/// Start the app with a handoff file, as `src-tauri/src/win_share.rs` does for "Share with". A
/// command line would be too short for a big selection.
fn send(paths: &[String]) -> std::io::Result<()> {
    let dir = std::env::temp_dir().join("QuickSharePlusHandoff");
    std::fs::create_dir_all(&dir)?;
    let id = uuid::Uuid::new_v4();
    let handoff = serde_json::json!({ "files": paths });
    std::fs::write(dir.join(format!("handoff-{id}.json")), handoff.to_string())?;
    // Let the app come to the front. SAFETY: no pointers involved.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    std::process::Command::new(app_path()?)
        .arg(format!("--share-handoff={id}"))
        .spawn()
        .map(drop)
}

#[implement(IExplorerCommand)]
struct SendCommand;

impl IExplorerCommand_Impl for SendCommand_Impl {
    fn GetTitle(&self, _: Ref<IShellItemArray>) -> Result<PWSTR> {
        unsafe { SHStrDupW(w!("Send with QuickShare+")) }
    }

    fn GetIcon(&self, _: Ref<IShellItemArray>) -> Result<PWSTR> {
        let icon = HSTRING::from(format!("{},0", app_path()?.display()));
        unsafe { SHStrDupW(&icon) }
    }

    fn GetToolTip(&self, _: Ref<IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(CLSID)
    }

    fn GetState(&self, _: Ref<IShellItemArray>, _: BOOL) -> Result<u32> {
        Ok(ECS_ENABLED.0 as u32)
    }

    fn Invoke(&self, items: Ref<IShellItemArray>, _: Ref<IBindCtx>) -> Result<()> {
        let paths = selected_paths(items.ok()?)?;
        if paths.is_empty() {
            return Err(E_INVALIDARG.into());
        }
        Ok(send(&paths)?)
    }

    fn GetFlags(&self) -> Result<u32> {
        Ok(ECF_DEFAULT.0 as u32)
    }

    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<windows_core::IUnknown>,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let command: IExplorerCommand = SendCommand.into();
        // SAFETY: COM passes a valid interface id and out pointer.
        unsafe { command.query(iid, object).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

/// # Safety
/// Called by COM with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    iid: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    *object = std::ptr::null_mut();
    if *class != CLSID {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory.into();
    factory.query(iid, object)
}

/// The helper process ends by itself, so there is no need to unload earlier.
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        IShellItem, SHCreateItemFromParsingName, SHCreateShellItemArrayFromShellItem,
    };

    fn selection(path: &Path) -> IShellItemArray {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(path), None::<&IBindCtx>).unwrap();
            SHCreateShellItemArrayFromShellItem(&item).unwrap()
        }
    }

    #[test]
    fn com_gets_the_command_and_it_reads_the_selection() {
        let exe = std::env::current_exe().unwrap();
        let items = selection(&exe);
        unsafe {
            let mut factory: Option<IClassFactory> = None;
            let hr = DllGetClassObject(&CLSID, &IClassFactory::IID, &mut factory as *mut _ as _);
            assert_eq!(hr, S_OK);
            let command: IExplorerCommand = factory.unwrap().CreateInstance(None).unwrap();
            let title = command.GetTitle(&items).unwrap();
            assert_eq!(title.to_string().unwrap(), "Send with QuickShare+");
            CoTaskMemFree(Some(title.0 as _));

            let mut other: *mut c_void = std::ptr::null_mut();
            let hr = DllGetClassObject(&GUID::zeroed(), &IClassFactory::IID, &mut other);
            assert_eq!(hr, CLASS_E_CLASSNOTAVAILABLE);
        }
        assert_eq!(selected_paths(&items).unwrap(), [exe.to_str().unwrap()]);
    }

    #[test]
    fn both_packages_register_the_command() {
        let id = format!("{CLSID:?}").to_lowercase();
        for manifest in [
            include_str!("../../../src-tauri/windows/AppxManifest.xml"),
            include_str!("../../../src-tauri/windows/share-target/AppxManifest.xml"),
        ] {
            // The class itself, the verb for files and the verb for folders.
            assert_eq!(manifest.matches(&id).count(), 3);
            assert!(manifest.contains("Path=\"quickshare_plus_menu.dll\""));
        }
    }

    /// Uses the installed command the way Explorer does: `QSP_MENU_TEST_FILE=<path> cargo test
    /// -p qsp-shell-menu -- --ignored --nocapture`. The app should open with that file.
    #[test]
    #[ignore = "needs the app to be installed"]
    fn installed_command_opens_the_app() {
        let file = std::env::var_os("QSP_MENU_TEST_FILE").expect("QSP_MENU_TEST_FILE");
        let items = selection(Path::new(&file));
        unsafe {
            let command: IExplorerCommand =
                CoCreateInstance(&CLSID, None, CLSCTX_LOCAL_SERVER).unwrap();
            println!("title: {}", command.GetTitle(&items).unwrap().to_string().unwrap());
            println!("icon: {}", command.GetIcon(&items).unwrap().to_string().unwrap());
            command.Invoke(&items, None::<&IBindCtx>).unwrap();
        }
    }
}
