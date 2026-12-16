//! Reads the cluster: nodes, QEMU VMs and their `usbN` entries, the USB
//! devices on each node, and the USB resource mappings.

use futures::future::{BoxFuture, FutureExt};
use futures::stream::{self, StreamExt};
use serde::Serialize;
use serde_json::Value;

use crate::client::Api;
use crate::error::{Error, Result};
use crate::spec::{parse_device_id, property_pairs, UsbSpec, UsbTarget};

/// Requests in flight at one time while reading many VMs or nodes.
const PARALLEL: usize = 8;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    /// Cluster name, or the node name for a single host.
    pub cluster: String,
    pub nodes: Vec<Node>,
    pub vms: Vec<Vm>,
    pub devices: Vec<HostDevice>,
    pub mappings: Vec<Mapping>,
    /// Parts that could not be read, usually for lack of permission.
    pub warnings: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub name: String,
    pub online: bool,
    /// True if the node's USB device list was read. If false, the app cannot
    /// tell whether a device is connected, so it does not check.
    pub usb_listed: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Vm {
    pub vmid: u32,
    pub node: String,
    pub name: String,
    pub status: String,
    pub lock: Option<String>,
    /// How many `usbN` slots the VM can use (see `usb_slot_limit`).
    pub usb_slots: u32,
    pub usb: Vec<VmUsb>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct VmUsb {
    /// `usb0` to `usb13`.
    pub slot: String,
    /// The value after any pending change is applied.
    pub value: String,
    /// The value that is live now, if it differs from `value` or is removed.
    pub current: Option<String>,
    /// True if the entry has a change that waits for a VM restart.
    pub pending: bool,
    /// True if the entry is removed when the VM restarts.
    pub removing: bool,
    /// `host`, `port`, `mapping`, `spice` or `other`.
    pub kind: String,
    pub identity: String,
    pub label: String,
    pub detail: String,
    /// Keys of the host devices this entry covers now (see `HostDevice::key`).
    pub phys: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HostDevice {
    /// `node/bus-port` (or `node/bus:dev` for a device without a port path).
    pub key: String,
    pub node: String,
    pub bus: u32,
    pub devnum: u32,
    /// `bus-port.port`, the value for port passthrough.
    pub port: Option<String>,
    pub vendor: String,
    pub product: String,
    pub manufacturer: Option<String>,
    pub name: Option<String>,
    pub serial: Option<String>,
    pub speed: Option<String>,
    pub hub: bool,
    pub label: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Mapping {
    pub id: String,
    pub description: Option<String>,
    pub entries: Vec<MapEntry>,
    /// Keys of the host devices the mapping points at now.
    pub devices: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MapEntry {
    pub node: String,
    pub vendor: Option<String>,
    pub product: Option<String>,
    pub path: Option<String>,
}

pub fn config_path(node: &str, vmid: u32) -> String {
    format!("/nodes/{node}/qemu/{vmid}/config")
}

pub fn pending_path(node: &str, vmid: u32) -> String {
    format!("/nodes/{node}/qemu/{vmid}/pending")
}

fn as_u32(v: &Value) -> Option<u32> {
    v.as_u64().map(|n| n as u32).or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn as_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Slots `usb5` and up need machine version 7.1 or later and OS type `l26`
/// or Windows 8 or later (qemu-server, `$use_qemu_xhci`). Other VMs have 5.
/// A machine type with no version uses the newest QEMU, which is new enough.
pub fn usb_slot_limit(machine: Option<&str>, ostype: Option<&str>) -> u32 {
    const ALL: u32 = 14;
    const OLD: u32 = 5;
    let os_ok = matches!(ostype, Some("l26" | "win8" | "win10" | "win11"));
    let machine_ok = match machine {
        None => true,
        Some(m) => {
            // "pc-q35-7.1+pve0", "q35", or the property string "type=q35,viommu=virtio".
            let kind = m.split(',').next().unwrap_or("").trim_start_matches("type=");
            let version = kind.rsplit('-').next().filter(|v| v.contains('.')).map(|v| v.split('+').next().unwrap_or(v));
            match version {
                None => true,
                Some(v) => {
                    let mut parts = v.split('.').map(|n| n.parse::<u32>().unwrap_or(0));
                    let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
                    (major, minor) >= (7, 1)
                }
            }
        }
    };
    if os_ok && machine_ok {
        ALL
    } else {
        OLD
    }
}

/// The slot limit from a `/pending` list (the value after pending changes).
pub(crate) fn slot_limit_from_pending(pending: &Value) -> u32 {
    let value = |key: &str| {
        pending.as_array().into_iter().flatten().find(|i| i["key"].as_str() == Some(key)).and_then(|i| {
            if i.get("delete").is_some_and(|d| as_u32(d).unwrap_or(0) > 0) {
                None
            } else {
                as_text(&i["pending"]).or_else(|| as_text(&i["value"]))
            }
        })
    };
    usb_slot_limit(value("machine").as_deref(), value("ostype").as_deref())
}

/// The slot limit from a VM config (`GET .../config`).
pub(crate) fn slot_limit_from_config(cfg: &Value) -> u32 {
    usb_slot_limit(as_text(&cfg["machine"]).as_deref(), as_text(&cfg["ostype"]).as_deref())
}

pub(crate) fn slot_number(slot: &str) -> u32 {
    slot.trim_start_matches("usb").parse().unwrap_or(u32::MAX)
}

fn is_usb_key(k: &str) -> bool {
    k.strip_prefix("usb").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

fn hex(v: &Value) -> String {
    let s = as_text(v).unwrap_or_default();
    let s = s.trim_start_matches("0x");
    format!("{:0>4}", s.to_ascii_lowercase())
}

pub(crate) fn parse_host_device(node: &str, v: &Value) -> Option<HostDevice> {
    let bus = as_u32(&v["busnum"])?;
    let devnum = as_u32(&v["devnum"]).unwrap_or(0);
    let port = as_text(&v["usbpath"]).map(|p| format!("{bus}-{p}"));
    let vendor = hex(&v["vendid"]);
    let product = hex(&v["prodid"]);
    let manufacturer = as_text(&v["manufacturer"]);
    let name = as_text(&v["product"]);
    let hub = as_u32(&v["class"]) == Some(9);
    let label = match (&manufacturer, &name) {
        (Some(m), Some(p)) if !p.to_lowercase().starts_with(&m.to_lowercase()) => format!("{m} {p}"),
        (_, Some(p)) => p.clone(),
        (Some(m), None) => format!("{m} device"),
        (None, None) => format!("USB device {vendor}:{product}"),
    };
    let key = match &port {
        Some(p) => format!("{node}/{p}"),
        None => format!("{node}/{bus}:{devnum}"),
    };
    Some(HostDevice {
        key,
        node: node.to_string(),
        bus,
        devnum,
        port,
        vendor,
        product,
        manufacturer,
        name,
        serial: as_text(&v["serial"]),
        speed: as_text(&v["speed"]),
        hub,
        label,
    })
}

pub(crate) fn parse_mapping(v: &Value) -> Option<Mapping> {
    let id = as_text(&v["id"])?;
    let entries = v["map"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|e| e.as_str())
                .filter_map(|e| {
                    let pairs = property_pairs(e, "node");
                    let get = |k: &str| pairs.iter().find(|(pk, _)| pk == k).map(|(_, v)| v.clone());
                    let node = get("node")?;
                    let ids = get("id").and_then(|i| parse_device_id(&i));
                    Some(MapEntry {
                        node,
                        vendor: ids.as_ref().map(|i| i.0.clone()),
                        product: ids.map(|i| i.1),
                        path: get("path"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Mapping { id, description: as_text(&v["description"]), entries, devices: vec![] })
}

impl Inventory {
    pub fn vm(&self, node: &str, vmid: u32) -> Option<&Vm> {
        self.vms.iter().find(|v| v.vmid == vmid && v.node == node)
    }

    pub fn node(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.name == name)
    }

    pub fn mapping(&self, id: &str) -> Option<&Mapping> {
        self.mappings.iter().find(|m| m.id == id)
    }

    fn entry_matches(e: &MapEntry, d: &HostDevice) -> bool {
        if d.node != e.node {
            return false;
        }
        let id_ok = match (&e.vendor, &e.product) {
            (Some(v), Some(p)) => &d.vendor == v && &d.product == p,
            _ => true,
        };
        let path_ok = e.path.as_ref().is_none_or(|p| d.port.as_deref() == Some(p.as_str()));
        id_ok && path_ok && (e.vendor.is_some() || e.path.is_some())
    }

    /// Keys of the host devices on `node` that `spec` points at now.
    pub fn phys_for(&self, spec: &UsbSpec, node: &str) -> Vec<String> {
        let on_node = self.devices.iter().filter(|d| d.node == node);
        match &spec.target {
            UsbTarget::Device { vendor, product } => {
                on_node.filter(|d| !d.hub && &d.vendor == vendor && &d.product == product).map(|d| d.key.clone()).collect()
            }
            UsbTarget::Port { path } => {
                on_node.filter(|d| d.port.as_deref() == Some(path.as_str())).map(|d| d.key.clone()).collect()
            }
            UsbTarget::Mapping { name } => match self.mapping(name) {
                Some(m) => on_node
                    .filter(|d| m.entries.iter().any(|e| Self::entry_matches(e, d)))
                    .map(|d| d.key.clone())
                    .collect(),
                None => vec![],
            },
            _ => vec![],
        }
    }

    /// A short name and a detail line for an entry on `node`.
    pub fn describe(&self, spec: &UsbSpec, node: &str) -> (String, String) {
        let device = |key: &String| self.devices.iter().find(|d| &d.key == key);
        let first = self.phys_for(spec, node).first().and_then(device).map(|d| d.label.clone());
        match &spec.target {
            UsbTarget::Device { vendor, product } => {
                (first.unwrap_or_else(|| format!("Device {vendor}:{product}")), format!("{vendor}:{product}"))
            }
            UsbTarget::Port { path } => (format!("Port {path}"), first.unwrap_or_else(|| "Nothing connected".into())),
            UsbTarget::Mapping { name } => {
                let desc = self.mapping(name).and_then(|m| m.description.clone());
                (name.clone(), desc.or(first).unwrap_or_else(|| "Resource mapping".into()))
            }
            UsbTarget::Spice => ("SPICE redirect".into(), "USB from the SPICE client".into()),
            UsbTarget::Unknown(raw) => (raw.clone(), "Unknown USB entry".into()),
        }
    }

    pub(crate) fn make_usb_entry(&self, node: &str, vmid: u32, row: UsbRow) -> VmUsb {
        let UsbRow { slot, value, current, pending, removing } = row;
        let spec = UsbSpec::parse(&value);
        let (label, detail) = self.describe(&spec, node);
        VmUsb {
            identity: spec.identity(node, &format!("{node}/{vmid}/{slot}")),
            kind: spec.kind().into(),
            phys: self.phys_for(&spec, node),
            slot,
            value: spec.to_config(),
            current,
            pending,
            removing,
            label,
            detail,
        }
    }
}

/// One `usbN` key from the `/pending` list of a VM.
pub(crate) struct UsbRow {
    slot: String,
    value: String,
    current: Option<String>,
    pending: bool,
    removing: bool,
}

/// Reads the `usbN` keys from the `/pending` list of one VM, in slot order.
pub(crate) fn usb_rows(pending: &Value) -> Vec<UsbRow> {
    let mut rows: Vec<_> = pending
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let key = item["key"].as_str()?;
            if !is_usb_key(key) {
                return None;
            }
            let current = as_text(&item["value"]);
            let next = as_text(&item["pending"]);
            let removing = item.get("delete").is_some_and(|d| as_u32(d).unwrap_or(0) > 0);
            let value = next.clone().or_else(|| current.clone())?;
            let changed = removing || next.is_some();
            Some(UsbRow { slot: key.to_string(), value, current: if changed { current } else { None }, pending: changed, removing })
        })
        .collect();
    rows.sort_by_key(|r| slot_number(&r.slot));
    rows
}

/// Runs futures with at most `PARALLEL` in flight. The futures are boxed and
/// own their data: a stream of closures over borrowed items gives a future
/// that rustc cannot prove `Send`, and Tauri commands need `Send`.
async fn run_parallel<T: Send>(futures: Vec<BoxFuture<'_, T>>) -> Vec<T> {
    stream::iter(futures).buffer_unordered(PARALLEL).collect().await
}

pub async fn fetch<A: Api>(api: &A) -> Result<Inventory> {
    let mut warnings = vec![];

    let nodes_v = api.get("/nodes", &[]).await?;
    let mut nodes: Vec<Node> = nodes_v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| Some(Node { name: as_text(&n["node"])?, online: n["status"].as_str() == Some("online"), usb_listed: false }))
        .collect();
    nodes.sort_by(|a, b| a.name.cmp(&b.name));

    let cluster = match api.get("/cluster/status", &[]).await {
        Ok(v) => v
            .as_array()
            .into_iter()
            .flatten()
            .find(|e| e["type"].as_str() == Some("cluster"))
            .and_then(|e| as_text(&e["name"])),
        Err(_) => None,
    }
    .or_else(|| nodes.first().map(|n| n.name.clone()))
    .unwrap_or_else(|| "Proxmox VE".into());

    let resources = api.get("/cluster/resources", &[("type", "vm".to_string())]).await?;
    let mut vms: Vec<Vm> = resources
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["type"].as_str() == Some("qemu") && as_u32(&r["template"]).unwrap_or(0) == 0)
        .filter_map(|r| {
            let vmid = as_u32(&r["vmid"])?;
            Some(Vm {
                vmid,
                node: as_text(&r["node"])?,
                name: as_text(&r["name"]).unwrap_or_else(|| format!("VM {vmid}")),
                status: as_text(&r["status"]).unwrap_or_else(|| "unknown".into()),
                lock: as_text(&r["lock"]),
                usb_slots: crate::ops::MAX_USB_SLOTS,
                usb: vec![],
            })
        })
        .collect();
    vms.sort_by_key(|v| v.vmid);

    let online: Vec<String> = nodes.iter().filter(|n| n.online).map(|n| n.name.clone()).collect();
    for n in nodes.iter().filter(|n| !n.online) {
        warnings.push(format!("Node {} is offline.", n.name));
    }

    let device_reads: Vec<BoxFuture<'_, (String, Result<Value>)>> = online
        .iter()
        .cloned()
        .map(|node| {
            async move {
                let r = api.get(&format!("/nodes/{node}/hardware/usb"), &[]).await;
                (node, r)
            }
            .boxed()
        })
        .collect();
    let device_lists: Vec<(String, Result<Value>)> = run_parallel(device_reads).await;
    let mut devices = vec![];
    for (node, r) in device_lists {
        match r {
            Ok(list) => {
                devices.extend(list.as_array().into_iter().flatten().filter_map(|d| parse_host_device(&node, d)));
                if let Some(n) = nodes.iter_mut().find(|n| n.name == node) {
                    n.usb_listed = true;
                }
            }
            Err(e) => warnings.push(format!("Could not list USB devices on node {node}: {e}")),
        }
    }
    devices.sort_by(|a, b| (&a.node, a.bus, &a.port, a.devnum).cmp(&(&b.node, b.bus, &b.port, b.devnum)));

    let mut mappings: Vec<Mapping> = match api.get("/cluster/mapping/usb", &[]).await {
        Ok(list) => list.as_array().into_iter().flatten().filter_map(parse_mapping).collect(),
        // 501/404: a Proxmox version before 8.0 has no mappings.
        Err(Error::Api { status: 404 | 501, .. }) => vec![],
        Err(e) => {
            warnings.push(format!("Could not read USB resource mappings: {e}"));
            vec![]
        }
    };
    mappings.sort_by(|a, b| a.id.cmp(&b.id));

    let mut inv = Inventory { cluster, nodes, vms: vec![], devices, mappings, warnings };
    let mapping_devices: Vec<Vec<String>> = inv
        .mappings
        .iter()
        .map(|m| {
            let spec = UsbSpec::parse(&format!("mapping={}", m.id));
            m.entries.iter().flat_map(|e| inv.phys_for(&spec, &e.node)).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
        })
        .collect();
    for (m, d) in inv.mappings.iter_mut().zip(mapping_devices) {
        m.devices = d;
    }

    let vm_reads: Vec<BoxFuture<'_, (usize, Result<Value>)>> = vms
        .iter()
        .enumerate()
        .filter(|(_, v)| online.contains(&v.node))
        .map(|(i, vm)| {
            let path = pending_path(&vm.node, vm.vmid);
            async move { (i, api.get(&path, &[]).await) }.boxed()
        })
        .collect();
    let reads: Vec<(usize, Result<Value>)> = run_parallel(vm_reads).await;
    for (i, r) in reads {
        let (node, vmid) = (vms[i].node.clone(), vms[i].vmid);
        match r {
            Ok(list) => {
                vms[i].usb = usb_rows(&list).into_iter().map(|row| inv.make_usb_entry(&node, vmid, row)).collect();
                vms[i].usb_slots = slot_limit_from_pending(&list);
            }
            Err(e) => inv.warnings.push(format!("Could not read VM {vmid}: {e}")),
        }
    }
    inv.vms = vms;
    Ok(inv)
}
