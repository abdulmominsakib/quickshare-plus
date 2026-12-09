//! Menu bar icon animation driver. Event-driven: sleeps until the tray state changes and only
//! ticks while an animated state is showing; icon/title are only set when they actually change.

use std::time::Duration;

use tauri::image::Image;
use tauri::{AppHandle, Manager};

use crate::state::{AppState, RwLockExt, TrayActivityState, TransferFlow};
use crate::tray_icons as icons;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Idle,
    Paused,
    Pending,
    Sending,
    Receiving,
    Breathing,
    Done,
    Failed,
}

struct Frames {
    idle: Image<'static>,
    paused: Image<'static>,
    done: Image<'static>,
    failed: Image<'static>,
    pending: Vec<Image<'static>>,
    sending: Vec<Image<'static>>,
    receiving: Vec<Image<'static>>,
    breathing: Vec<Image<'static>>,
}

impl Frames {
    fn build() -> Self {
        Self {
            idle: icons::idle_icon(),
            paused: icons::paused_icon(),
            done: icons::check_icon(),
            failed: icons::alert_icon(),
            pending: (0..icons::PENDING_FRAMES).map(icons::pending_frame).collect(),
            sending: (0..icons::TRANSFER_FRAMES).map(icons::sending_frame).collect(),
            receiving: (0..icons::TRANSFER_FRAMES).map(icons::receiving_frame).collect(),
            breathing: (0..icons::BREATHING_FRAMES).map(icons::breathing_frame).collect(),
        }
    }

    fn count(&self, kind: Kind) -> usize {
        match kind {
            Kind::Pending => self.pending.len(),
            Kind::Sending => self.sending.len(),
            Kind::Receiving => self.receiving.len(),
            Kind::Breathing => self.breathing.len(),
            _ => 1,
        }
    }

    fn image(&self, kind: Kind, idx: usize) -> Image<'static> {
        match kind {
            Kind::Idle => self.idle.clone(),
            Kind::Paused => self.paused.clone(),
            Kind::Done => self.done.clone(),
            Kind::Failed => self.failed.clone(),
            Kind::Pending => self.pending[idx].clone(),
            Kind::Sending => self.sending[idx].clone(),
            Kind::Receiving => self.receiving[idx].clone(),
            Kind::Breathing => self.breathing[idx].clone(),
        }
    }
}

fn plan(state: &TrayActivityState) -> (Kind, String) {
    match state {
        TrayActivityState::Idle => (Kind::Idle, String::new()),
        TrayActivityState::Paused => (Kind::Paused, String::new()),
        TrayActivityState::PendingIncoming { .. } => (Kind::Pending, " Incoming".into()),
        TrayActivityState::Transferring {
            percent, direction, ..
        } => (
            match direction {
                TransferFlow::Sending => Kind::Sending,
                TransferFlow::Receiving => Kind::Receiving,
            },
            format!(" {percent}%"),
        ),
        TrayActivityState::Discovering { .. } | TrayActivityState::UsbBusy { .. } => {
            (Kind::Breathing, String::new())
        }
        TrayActivityState::Flash { label, ok } => (
            if *ok { Kind::Done } else { Kind::Failed },
            format!(" {label}"),
        ),
    }
}

fn interval(kind: Kind) -> Option<Duration> {
    match kind {
        Kind::Sending | Kind::Receiving => Some(Duration::from_millis(85)),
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
        let mut last_title: Option<String> = None;

        loop {
            let snapshot = handle.state::<AppState>().tray_state.read_safe().clone();
            let (kind, title) = plan(&snapshot);
            if last_kind != Some(kind) {
                frame = 0;
                last_kind = Some(kind);
            }
            let idx = frame % frames.count(kind);

            if let Some(tray) = handle.tray_by_id(&tray_id) {
                if last_icon != Some((kind, idx)) {
                    let _ = tray.set_icon_templated(Some(frames.image(kind, idx)));
                    last_icon = Some((kind, idx));
                }
                if last_title.as_deref() != Some(title.as_str()) {
                    let _ = tray.set_title(Some(title.as_str()));
                    last_title = Some(title);
                }
            }

            let st = handle.state::<AppState>();
            match interval(kind) {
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
