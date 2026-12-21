//! Menu bar icon animation driver. Event-driven: sleeps until the tray state changes and only
//! ticks while an animated state is showing; icon/title are only set when they actually change.

use std::time::Duration;

use tauri::image::Image;
use tauri::{AppHandle, Manager};

use crate::state::{AppState, RwLockExt, TrayActivityState, TransferFlow};
use crate::tray_icons as icons;

#[derive(Clone, PartialEq, Eq, Debug)]
enum Kind {
    Idle,
    Paused,
    Pending,
    Progress(TransferFlow, u8),
    Breathing,
    Flash { ok: bool, label: String },
}

struct Frames {
    idle: Image<'static>,
    paused: Image<'static>,
    pending: Vec<Image<'static>>,
    breathing: Vec<Image<'static>>,
}

impl Frames {
    fn build() -> Self {
        Self {
            idle: icons::idle_icon(),
            paused: icons::paused_icon(),
            pending: (0..icons::PENDING_FRAMES).map(icons::pending_frame).collect(),
            breathing: (0..icons::BREATHING_FRAMES).map(icons::breathing_frame).collect(),
        }
    }

    fn count(&self, kind: &Kind) -> usize {
        match kind {
            Kind::Pending => self.pending.len(),
            Kind::Breathing => self.breathing.len(),
            _ => 1,
        }
    }

    fn image(&self, kind: &Kind, idx: usize) -> Image<'static> {
        match kind {
            Kind::Idle => self.idle.clone(),
            Kind::Paused => self.paused.clone(),
            Kind::Pending => self.pending[idx].clone(),
            #[cfg(target_os = "macos")]
            Kind::Progress(direction, percent) => icons::progress_pill_icon(*percent, *direction),
            #[cfg(not(target_os = "macos"))]
            Kind::Progress(direction, percent) => icons::progress_square_icon(*percent, *direction),
            Kind::Breathing => self.breathing[idx].clone(),
            #[cfg(target_os = "macos")]
            Kind::Flash { ok, label } => icons::flash_pill_icon(*ok, label),
            #[cfg(not(target_os = "macos"))]
            Kind::Flash { ok, .. } => icons::flash_square_icon(*ok),
        }
    }
}

#[cfg(target_os = "macos")]
fn is_templated(kind: &Kind) -> bool {
    !matches!(kind, Kind::Progress(..) | Kind::Flash { .. })
}

#[cfg(not(target_os = "macos"))]
fn tooltip_for(state: &TrayActivityState) -> String {
    match state {
        TrayActivityState::Idle => "QuickShare+ — Ready".into(),
        TrayActivityState::Paused => "QuickShare+ — Paused".into(),
        TrayActivityState::PendingIncoming { count } => {
            if *count > 1 {
                format!("QuickShare+ — {count} incoming transfers")
            } else {
                "QuickShare+ — Incoming transfer".into()
            }
        }
        TrayActivityState::Transferring {
            percent, direction, ..
        } => {
            let verb = match direction {
                TransferFlow::Sending => "Sending",
                TransferFlow::Receiving => "Receiving",
            };
            format!("QuickShare+ — {verb} {}%", (*percent).min(100))
        }
        TrayActivityState::Discovering { label } | TrayActivityState::UsbBusy { label } => {
            format!("QuickShare+ — {label}")
        }
        TrayActivityState::Flash { label, .. } => format!("QuickShare+ — {label}"),
    }
}

fn plan(state: &TrayActivityState) -> (Kind, String) {
    match state {
        TrayActivityState::Idle => (Kind::Idle, String::new()),
        TrayActivityState::Paused => (Kind::Paused, String::new()),
        TrayActivityState::PendingIncoming { .. } => (Kind::Pending, " Incoming".into()),
        TrayActivityState::Transferring {
            percent, direction, ..
        } => (Kind::Progress(*direction, (*percent).min(100)), String::new()),
        TrayActivityState::Discovering { .. } | TrayActivityState::UsbBusy { .. } => {
            (Kind::Breathing, String::new())
        }
        TrayActivityState::Flash { label, ok } => (
            Kind::Flash {
                ok: *ok,
                label: label.clone(),
            },
            String::new(),
        ),
    }
}

fn interval(kind: &Kind) -> Option<Duration> {
    match kind {
        Kind::Pending => Some(Duration::from_millis(90)),
        Kind::Breathing => Some(Duration::from_millis(100)),
        _ => None,
    }
}

pub fn spawn_driver(handle: AppHandle, tray_id: tauri::tray::TrayIconId) {
    tauri::async_runtime::spawn(async move {
        let frames = Frames::build();
        let mut frame: usize = 0;
        let mut last_kind: Option<Kind> = None;
        let mut last_icon: Option<(Kind, usize)> = None;
        #[cfg(target_os = "macos")]
        let mut last_title: Option<String> = None;
        #[cfg(not(target_os = "macos"))]
        let mut last_tooltip: Option<String> = None;

        loop {
            let snapshot = handle.state::<AppState>().tray_state.read_safe().clone();
            let (kind, title) = plan(&snapshot);
            #[cfg(not(target_os = "macos"))]
            let _ = &title;
            if last_kind.as_ref() != Some(&kind) {
                frame = 0;
                last_kind = Some(kind.clone());
            }
            let idx = frame % frames.count(&kind);

            if let Some(tray) = handle.tray_by_id(&tray_id) {
                let icon_key = (kind.clone(), idx);
                if last_icon.as_ref() != Some(&icon_key) {
                    #[cfg(target_os = "macos")]
                    if is_templated(&kind) {
                        let _ = tray.set_icon_templated(Some(frames.image(&kind, idx)));
                    } else {
                        let _ = tray.set_icon(Some(frames.image(&kind, idx)));
                    }
                    #[cfg(not(target_os = "macos"))]
                    let _ = tray.set_icon(Some(frames.image(&kind, idx)));
                    last_icon = Some(icon_key);
                }
                #[cfg(target_os = "macos")]
                if last_title.as_deref() != Some(title.as_str()) {
                    let _ = tray.set_title(Some(title.as_str()));
                    last_title = Some(title);
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let tip = tooltip_for(&snapshot);
                    if last_tooltip.as_deref() != Some(tip.as_str()) {
                        let _ = tray.set_tooltip(Some(tip.as_str()));
                        last_tooltip = Some(tip);
                    }
                }
            }

            let st = handle.state::<AppState>();
            match interval(&kind) {
                Some(d) => {
                    tokio::select! {
                        _ = tokio::time::sleep(d) => frame = frame.wrapping_add(1),
                        _ = st.tray_notify.notified() => {}
                    }
                }
                None => st.tray_notify.notified().await,
            }
        }
    });
}
