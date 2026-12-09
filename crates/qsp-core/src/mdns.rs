use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, RwLock};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use tokio::sync::broadcast;
use tracing::{debug, warn};

use crate::endpoint::{
    format_mdns_instance_name, parse_mdns_endpoint_id, EndpointInfo, MDNS_SERVICE_TYPE,
};
use crate::error::{QspError, Result};
use crate::qr::QuickShareQrSender;
use crate::types::{DeviceType, QspEvent, RemoteDeviceInfo};

pub struct MdnsService {
    daemon: ServiceDaemon,
    self_endpoint_id: String,
    registered_fullname: RwLock<Option<String>>,
    peers: Arc<RwLock<HashMap<String, RemoteDeviceInfo>>>,
    qr_sender: Arc<RwLock<Option<Arc<QuickShareQrSender>>>>,
    _browse_task: tokio::task::JoinHandle<()>,
}

impl MdnsService {
    pub fn start(
        self_endpoint_id: [u8; 4],
        event_tx: broadcast::Sender<QspEvent>,
    ) -> Result<Self> {
        let daemon = ServiceDaemon::new()
            .map_err(|e| QspError::Protocol(format!("Failed to start mDNS daemon: {e}")))?;

        let self_id_str = String::from_utf8_lossy(&self_endpoint_id).into_owned();
        let peers: Arc<RwLock<HashMap<String, RemoteDeviceInfo>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let qr_sender: Arc<RwLock<Option<Arc<QuickShareQrSender>>>> =
            Arc::new(RwLock::new(None));

        let receiver = daemon
            .browse(MDNS_SERVICE_TYPE)
            .map_err(|e| QspError::Protocol(format!("Failed to browse mDNS: {e}")))?;

        let peers_clone = Arc::clone(&peers);
        let qr_clone = Arc::clone(&qr_sender);
        let self_id_clone = self_id_str.clone();

        let browse_task = tokio::spawn(async move {
            while let Ok(event) = receiver.recv_async().await {
                match event {
                    ServiceEvent::ServiceResolved(info) => {
                        let fullname = info.get_fullname().to_string();
                        let ep_id = parse_mdns_endpoint_id(&fullname)
                            .unwrap_or_else(|| fullname.clone());

                        if ep_id == self_id_clone {
                            continue;
                        }

                        let txt_n = info.get_property_val_str("n");
                        let endpoint_info = txt_n.and_then(EndpointInfo::decode_txt_n);

                        let mut device_name = endpoint_info
                            .as_ref()
                            .and_then(|ei| ei.name.clone())
                            .unwrap_or_else(|| "Nearby Device".to_string());
                        let mut qr_paired = false;

                        if let Some(ei) = &endpoint_info {
                            if let Some(qr_data) = &ei.qr_code_data {
                                if let Some(sender) = qr_clone.read().ok().and_then(|g| g.clone()) {
                                    if qr_data == &sender.advertising_token {
                                        qr_paired = true;
                                    } else if qr_data.len() > 28 {
                                        if let Some(decrypted) = sender.decrypt_receiver_name(qr_data) {
                                            device_name = decrypted;
                                            qr_paired = true;
                                        }
                                    }
                                }
                            }
                        }

                        let device_type = endpoint_info
                            .as_ref()
                            .map(|ei| ei.device_type)
                            .unwrap_or(DeviceType::Unknown);

                        let port = info.get_port();
                        let mut addresses: Vec<SocketAddr> = info
                            .get_addresses_v4()
                            .into_iter()
                            .map(|ip| SocketAddr::new(IpAddr::V4(*ip), port))
                            .collect();
                        for ip in info.get_addresses() {
                            if let IpAddr::V6(v6) = ip {
                                if !v6.is_unicast_link_local() {
                                    addresses.push(SocketAddr::new(IpAddr::V6(*v6), port));
                                }
                            }
                        }
                        if addresses.is_empty() {
                            for ip in info.get_addresses() {
                                addresses.push(SocketAddr::new(*ip, port));
                            }
                        }

                        if addresses.is_empty() || port == 0 {
                            continue;
                        }

                        let device = RemoteDeviceInfo {
                            id: ep_id.clone(),
                            name: device_name,
                            device_type,
                            addresses,
                            port,
                            qr_paired,
                            fingerprint: None,
                        };
                        if let Ok(mut map) = peers_clone.write() {
                            map.insert(ep_id, device.clone());
                        }
                        let _ = event_tx.send(QspEvent::DeviceFound { device });
                    }
                    ServiceEvent::ServiceRemoved(_ty, fullname) => {
                        let ep_id = parse_mdns_endpoint_id(&fullname)
                            .unwrap_or_else(|| fullname.clone());
                        let removed = peers_clone
                            .write()
                            .ok()
                            .and_then(|mut m| m.remove(&ep_id));
                        if removed.is_some() {
                            let _ = event_tx.send(QspEvent::DeviceLost { id: ep_id });
                        }
                    }
                    other => {
                        debug!("mDNS browse event: {:?}", other);
                    }
                }
            }
        });

        Ok(Self {
            daemon,
            self_endpoint_id: self_id_str,
            registered_fullname: RwLock::new(None),
            peers,
            qr_sender,
            _browse_task: browse_task,
        })
    }

    pub fn set_qr_sender(&self, sender: Option<Arc<QuickShareQrSender>>) {
        if let Ok(mut g) = self.qr_sender.write() {
            *g = sender;
        }
    }

    pub fn advertise(
        &self,
        endpoint_id: &[u8; 4],
        device_name: &str,
        port: u16,
        qr_advertising_token: Option<Vec<u8>>,
    ) -> Result<()> {
        self.stop_advertising();

        let instance_name = format_mdns_instance_name(endpoint_id);
        let endpoint_info = EndpointInfo::new(device_name, DeviceType::Laptop, qr_advertising_token);
        let txt_n = endpoint_info.encode_txt_n();

        let host_label = format!(
            "{}.local.",
            hostname::get()
                .ok()
                .and_then(|h| h.into_string().ok())
                .unwrap_or_else(|| "QuickSharePlus".to_string())
                .replace('.', "-")
        );

        let local_ips: Vec<IpAddr> = local_ip_address::list_afinet_netifas()
            .unwrap_or_default()
            .into_iter()
            .map(|(_, ip)| ip)
            .filter(|ip| !ip.is_loopback())
            .collect();

        let properties = [("n", txt_n.as_str())];
        let service_info = ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            &instance_name,
            &host_label,
            local_ips.as_slice(),
            port,
            &properties[..],
        )
        .map_err(|e| QspError::Protocol(format!("Invalid mDNS service info: {e}")))?
        .enable_addr_auto();

        let fullname = service_info.get_fullname().to_string();
        self.daemon
            .register(service_info)
            .map_err(|e| QspError::Protocol(format!("Failed to register mDNS service: {e}")))?;

        if let Ok(mut g) = self.registered_fullname.write() {
            *g = Some(fullname);
        }
        Ok(())
    }

    pub fn stop_advertising(&self) {
        let prev = self
            .registered_fullname
            .write()
            .ok()
            .and_then(|mut g| g.take());
        if let Some(fullname) = prev {
            if let Err(e) = self.daemon.unregister(&fullname) {
                warn!("Failed to unregister mDNS service {fullname}: {e}");
            }
        }
    }

    pub fn peers(&self) -> Vec<RemoteDeviceInfo> {
        self.peers
            .read()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn get_peer(&self, id: &str) -> Option<RemoteDeviceInfo> {
        self.peers.read().ok().and_then(|m| m.get(id).cloned())
    }

    pub fn is_advertising(&self) -> bool {
        self.registered_fullname
            .read()
            .map(|g| g.is_some())
            .unwrap_or(false)
    }

    pub fn self_endpoint_id(&self) -> &str {
        &self.self_endpoint_id
    }

    pub fn shutdown(&self) {
        self.stop_advertising();
        let _ = self.daemon.shutdown();
    }
}
