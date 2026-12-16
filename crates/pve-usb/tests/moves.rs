//! Runs the inventory and the move logic against a fake Proxmox API.

use std::collections::BTreeMap;
use std::sync::Mutex;

use pve_usb::error::{Error, Result};
use pve_usb::ops::{self, DeviceRef, SlotRef, VmRef};
use pve_usb::{inventory, Api, Inventory};
use serde_json::{json, Value};

struct Vm {
    node: &'static str,
    vmid: u32,
    running: bool,
    config: BTreeMap<String, String>,
    digest: u32,
}

#[derive(Default)]
struct Fake {
    vms: Mutex<Vec<Vm>>,
    /// node -> `/hardware/usb` list
    devices: BTreeMap<&'static str, Value>,
    mappings: Value,
    /// Writes to this VM fail, to test the rollback.
    fail_vm: Option<u32>,
    /// A write that sets this value fails, to test the group undo.
    fail_value: Option<&'static str>,
    /// Running VMs keep USB changes pending (no hotplug).
    no_hotplug: bool,
}

fn dev(bus: u32, path: &str, vend: &str, prod: &str, name: &str) -> Value {
    json!({ "busnum": bus, "devnum": 5, "usbpath": path, "vendid": vend, "prodid": prod, "product": name, "manufacturer": "Acme", "class": 0, "speed": "12" })
}

fn fake() -> Fake {
    let vm = |node, vmid, running, usb: &[(&str, &str)]| Vm {
        node,
        vmid,
        running,
        config: usb.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        digest: 1,
    };
    Fake {
        vms: Mutex::new(vec![
            vm("pve1", 100, true, &[("usb0", "host=046d:c52b")]),
            vm("pve1", 101, false, &[]),
            vm("pve1", 102, false, &[("usb0", "host=1-2"), ("usb1", "spice")]),
            vm("pve2", 200, false, &[("usb0", "mapping=kb,usb3=1")]),
        ]),
        devices: BTreeMap::from([
            ("pve1", json!([dev(1, "2", "046d", "c52b", "Receiver"), dev(1, "3", "0951", "1666", "Stick"), { "busnum": 1, "devnum": 1, "class": 9, "vendid": "1d6b", "prodid": "0002" }])),
            ("pve2", json!([dev(3, "1.4", "04d9", "0006", "Keyboard")])),
        ]),
        mappings: json!([{ "id": "kb", "description": "Desk keyboard", "map": ["node=pve1,id=0951:1666,path=1-3", "node=pve2,id=04d9:0006"] }]),
        ..Default::default()
    }
}

fn not_found(path: &str) -> Error {
    Error::Api { status: 404, message: format!("no such path {path}") }
}

impl Fake {
    fn vm_path(path: &str) -> Option<(String, u32, String)> {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        match parts.as_slice() {
            ["nodes", node, "qemu", id, what] => Some((node.to_string(), id.parse().ok()?, what.to_string())),
            _ => None,
        }
    }

    fn config(&self, node: &str, vmid: u32) -> Option<BTreeMap<String, String>> {
        self.vms.lock().unwrap().iter().find(|v| v.node == node && v.vmid == vmid).map(|v| v.config.clone())
    }
}

impl Api for Fake {
    async fn get(&self, path: &str, _query: &[(&str, String)]) -> Result<Value> {
        match path {
            "/nodes" => return Ok(json!([{ "node": "pve1", "status": "online" }, { "node": "pve2", "status": "online" }])),
            "/cluster/status" => return Ok(json!([{ "type": "cluster", "name": "lab" }])),
            "/cluster/mapping/usb" => return Ok(self.mappings.clone()),
            "/cluster/resources" => {
                let vms = self.vms.lock().unwrap();
                return Ok(Value::Array(
                    vms.iter()
                        .map(|v| json!({ "type": "qemu", "vmid": v.vmid, "node": v.node, "name": format!("vm{}", v.vmid), "status": if v.running { "running" } else { "stopped" }, "template": 0 }))
                        .collect(),
                ));
            }
            _ => {}
        }
        if let Some(node) = path.strip_prefix("/nodes/").and_then(|p| p.strip_suffix("/hardware/usb")) {
            return self.devices.get(node).cloned().ok_or_else(|| not_found(path));
        }
        let (node, vmid, what) = Self::vm_path(path).ok_or_else(|| not_found(path))?;
        let vms = self.vms.lock().unwrap();
        let vm = vms.iter().find(|v| v.node == node && v.vmid == vmid).ok_or_else(|| not_found(path))?;
        match what.as_str() {
            "config" => {
                let mut m: serde_json::Map<String, Value> = vm.config.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
                m.insert("digest".into(), json!(vm.digest.to_string()));
                Ok(Value::Object(m))
            }
            "pending" => Ok(Value::Array(vm.config.iter().map(|(k, v)| json!({ "key": k, "value": v })).collect())),
            _ => Err(not_found(path)),
        }
    }

    async fn put(&self, path: &str, form: &[(&str, String)]) -> Result<Value> {
        let (node, vmid, _) = Self::vm_path(path).ok_or_else(|| not_found(path))?;
        if self.fail_vm == Some(vmid) || form.iter().any(|(_, v)| Some(v.as_str()) == self.fail_value) {
            return Err(Error::Api { status: 500, message: "hotplug failed".into() });
        }
        let mut vms = self.vms.lock().unwrap();
        let vm = vms.iter_mut().find(|v| v.node == node && v.vmid == vmid).ok_or_else(|| not_found(path))?;
        if self.no_hotplug && vm.running {
            return Err(Error::Api { status: 500, message: "test does not model pending changes".into() });
        }
        for (k, v) in form {
            match *k {
                "digest" if v != &vm.digest.to_string() => return Err(Error::Api { status: 500, message: "digest mismatch".into() }),
                "digest" => {}
                "delete" => {
                    vm.config.remove(v);
                }
                key => {
                    vm.config.insert(key.to_string(), v.clone());
                }
            }
        }
        vm.digest += 1;
        Ok(Value::Null)
    }
}

async fn inv(api: &Fake) -> Inventory {
    inventory::fetch(api).await.unwrap()
}

fn to(node: &str, vmid: u32) -> VmRef {
    VmRef { node: node.into(), vmid }
}

#[tokio::test]
async fn inventory_reads_everything() {
    let api = fake();
    let inv = inv(&api).await;
    assert_eq!(inv.cluster, "lab");
    assert_eq!(inv.vms.len(), 4);
    assert!(inv.warnings.is_empty(), "{:?}", inv.warnings);
    let hub = inv.devices.iter().find(|d| d.vendor == "1d6b").unwrap();
    assert!(hub.hub && hub.port.is_none());
    let recv = inv.devices.iter().find(|d| d.product == "c52b").unwrap();
    assert_eq!(recv.port.as_deref(), Some("1-2"));
    assert_eq!(recv.label, "Acme Receiver");

    let vm100 = inv.vm("pve1", 100).unwrap();
    assert_eq!(vm100.usb[0].phys, vec!["pve1/1-2".to_string()]);
    // The port entry on 102 covers the same physical device as host=046d:c52b on 100.
    let vm102 = inv.vm("pve1", 102).unwrap();
    assert_eq!(vm102.usb[0].phys, vm100.usb[0].phys);
    assert_eq!(vm102.usb[1].kind, "spice");

    let kb = inv.mapping("kb").unwrap();
    assert_eq!(kb.devices, vec!["pve1/1-3".to_string(), "pve2/3-1.4".to_string()]);
    let vm200 = inv.vm("pve2", 200).unwrap();
    assert_eq!(vm200.usb[0].label, "kb");
    assert_eq!(vm200.usb[0].phys, vec!["pve2/3-1.4".to_string()]);
}

#[tokio::test]
async fn move_host_device_between_vms() {
    let api = fake();
    let inv = inv(&api).await;
    let dev = DeviceRef { spec: "host=046d:c52b".into(), node: Some("pve1".into()), source: Some(SlotRef { node: "pve1".into(), vmid: 100, slot: "usb0".into() }) };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 101)), true).await;
    assert!(r.ok, "{:?}", r.steps);
    assert!(api.config("pve1", 100).unwrap().is_empty());
    assert_eq!(api.config("pve1", 101).unwrap()["usb0"], "host=046d:c52b");
    // The port entry on 102 pointed at the same device, so it is removed too.
    assert!(!api.config("pve1", 102).unwrap().contains_key("usb0"));
    assert_eq!(api.config("pve1", 102).unwrap()["usb1"], "spice");
}

#[tokio::test]
async fn move_to_same_vm_does_nothing() {
    let api = fake();
    let inv = inv(&api).await;
    let dev = DeviceRef { spec: "host=046d:c52b".into(), node: Some("pve1".into()), source: Some(SlotRef { node: "pve1".into(), vmid: 100, slot: "usb0".into() }) };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 100)), true).await;
    assert!(r.ok);
    assert_eq!(api.config("pve1", 100).unwrap()["usb0"], "host=046d:c52b");
}

#[tokio::test]
async fn host_device_cannot_change_node() {
    let api = fake();
    let inv = inv(&api).await;
    let dev = DeviceRef { spec: "host=046d:c52b".into(), node: Some("pve1".into()), source: None };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve2", 200)), true).await;
    assert!(!r.ok);
    assert!(r.steps[0].message.contains("resource mapping"));
    assert_eq!(api.config("pve1", 100).unwrap()["usb0"], "host=046d:c52b");
}

#[tokio::test]
async fn mapping_moves_across_nodes_and_keeps_options() {
    let api = fake();
    let inv = inv(&api).await;
    let dev = DeviceRef { spec: "mapping=kb,usb3=1".into(), node: None, source: Some(SlotRef { node: "pve2".into(), vmid: 200, slot: "usb0".into() }) };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 101)), true).await;
    assert!(r.ok, "{:?}", r.steps);
    assert!(api.config("pve2", 200).unwrap().is_empty());
    assert_eq!(api.config("pve1", 101).unwrap()["usb0"], "mapping=kb,usb3=1");
}

#[tokio::test]
async fn new_entry_takes_lowest_free_slot() {
    let api = fake();
    let inv = inv(&api).await;
    let dev = DeviceRef { spec: "host=0951:1666".into(), node: Some("pve1".into()), source: None };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 100)), true).await;
    assert!(r.ok, "{:?}", r.steps);
    assert_eq!(api.config("pve1", 100).unwrap()["usb1"], "host=0951:1666");
}

#[tokio::test]
async fn failed_add_puts_source_back() {
    let mut api = fake();
    api.fail_vm = Some(101);
    let inv = inv(&api).await;
    let dev = DeviceRef { spec: "host=046d:c52b".into(), node: Some("pve1".into()), source: Some(SlotRef { node: "pve1".into(), vmid: 100, slot: "usb0".into() }) };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 101)), true).await;
    assert!(!r.ok);
    assert_eq!(api.config("pve1", 100).unwrap()["usb0"], "host=046d:c52b");
    assert_eq!(api.config("pve1", 102).unwrap()["usb0"], "host=1-2");
    assert!(r.steps.iter().any(|s| s.message.starts_with("Put host=046d:c52b back")));
}

#[tokio::test]
async fn stale_inventory_is_refused() {
    let api = fake();
    let inv = inv(&api).await;
    api.vms.lock().unwrap()[0].config.insert("usb0".into(), "host=dead:beef".into());
    let r = ops::detach(&api, &inv, &SlotRef { node: "pve1".into(), vmid: 100, slot: "usb0".into() }, true).await;
    assert!(!r.ok);
    assert!(r.steps[0].message.contains("changed since the last refresh"));
    assert_eq!(api.config("pve1", 100).unwrap()["usb0"], "host=dead:beef");
}

#[tokio::test]
async fn group_moves_all_or_nothing() {
    let api = fake();
    let inv = inv(&api).await;
    let devices = vec![
        DeviceRef { spec: "mapping=kb".into(), node: None, source: None },
        DeviceRef { spec: "host=046d:c52b".into(), node: Some("pve1".into()), source: None },
    ];
    let r = ops::apply_group(&api, &inv, &devices, Some(&to("pve2", 200)), true).await;
    assert!(!r.ok, "the pve1 host device cannot go to pve2");
    assert!(r.steps[0].message.contains("Nothing changed"), "{:?}", r.steps);
    assert!(r.steps.iter().any(|s| s.message.contains("resource mapping")));
    // Nothing moved, not even the device that could.
    assert_eq!(api.config("pve2", 200).unwrap()["usb0"], "mapping=kb,usb3=1");
    assert_eq!(api.config("pve1", 100).unwrap()["usb0"], "host=046d:c52b");

    let r = ops::apply_group(&api, &inv, &devices, Some(&to("pve1", 101)), true).await;
    assert!(r.ok, "{:?}", r.steps);
    let cfg = api.config("pve1", 101).unwrap();
    assert_eq!(cfg["usb0"], "mapping=kb");
    assert_eq!(cfg["usb1"], "host=046d:c52b");
    assert!(api.config("pve2", 200).unwrap().is_empty());

    // Releasing the group removes the devices from every VM.
    let inv = inventory::fetch(&api).await.unwrap();
    let r = ops::apply_group(&api, &inv, &devices, None, true).await;
    assert!(r.ok, "{:?}", r.steps);
    assert!(api.config("pve1", 101).unwrap().is_empty());
}

#[tokio::test]
async fn failed_group_write_undoes_earlier_moves() {
    let mut api = fake();
    api.fail_value = Some("host=046d:c52b");
    let inv = inv(&api).await;
    let devices = vec![
        DeviceRef { spec: "mapping=kb".into(), node: None, source: None },
        DeviceRef { spec: "host=046d:c52b".into(), node: Some("pve1".into()), source: None },
    ];
    let r = ops::apply_group(&api, &inv, &devices, Some(&to("pve1", 101)), true).await;
    assert!(!r.ok);
    // The mapping moved first, then the host device failed: everything is back.
    assert!(api.config("pve1", 101).unwrap().is_empty(), "{:?}", r.steps);
    assert_eq!(api.config("pve2", 200).unwrap()["usb0"], "mapping=kb,usb3=1");
    assert_eq!(api.config("pve1", 102).unwrap()["usb0"], "host=1-2");
    assert!(r.steps.iter().any(|s| s.message.starts_with("Undoing")));
}

#[tokio::test]
async fn device_that_is_not_connected_is_refused() {
    let api = fake();
    let inv = inv(&api).await;
    let dev = DeviceRef { spec: "host=dead:beef".into(), node: Some("pve1".into()), source: None };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 101)), true).await;
    assert!(!r.ok);
    assert!(r.steps[0].message.contains("not connected"), "{:?}", r.steps);
    assert!(api.config("pve1", 101).unwrap().is_empty());

    let dev = DeviceRef { spec: "host=1-9".into(), node: Some("pve1".into()), source: None };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 101)), true).await;
    assert!(r.steps[0].message.contains("Nothing is connected to port 1-9"), "{:?}", r.steps);
}

#[tokio::test]
async fn token_session_cannot_touch_host_entries() {
    let api = fake();
    let inv = inv(&api).await;
    let dev = DeviceRef { spec: "host=0951:1666".into(), node: Some("pve1".into()), source: None };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 101)), false).await;
    assert!(!r.ok && r.steps[0].message.contains("root@pam"));

    // The mapping covers the receiver on pve1 only through 0951:1666, which
    // no VM uses, so a token may move it.
    let dev = DeviceRef { spec: "mapping=kb".into(), node: None, source: None };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 101)), false).await;
    assert!(r.ok, "{:?}", r.steps);

    // Releasing a group that holds a host entry needs root: nothing changes.
    let inv = inventory::fetch(&api).await.unwrap();
    let devices = vec![
        DeviceRef { spec: "mapping=kb".into(), node: None, source: None },
        DeviceRef { spec: "host=046d:c52b".into(), node: Some("pve1".into()), source: None },
    ];
    let r = ops::apply_group(&api, &inv, &devices, None, false).await;
    assert!(!r.ok);
    assert_eq!(api.config("pve1", 101).unwrap()["usb0"], "mapping=kb");
    assert_eq!(api.config("pve1", 100).unwrap()["usb0"], "host=046d:c52b");
}

#[tokio::test]
async fn group_with_one_device_twice_is_refused() {
    let api = fake();
    let inv = inv(&api).await;
    // Port 1-3 and the mapping's pve1 entry are the same stick.
    let devices = vec![
        DeviceRef { spec: "mapping=kb".into(), node: None, source: None },
        DeviceRef { spec: "host=1-3".into(), node: Some("pve1".into()), source: None },
    ];
    let r = ops::apply_group(&api, &inv, &devices, Some(&to("pve1", 101)), true).await;
    assert!(!r.ok);
    assert!(r.steps.iter().any(|s| s.message.contains("same device")), "{:?}", r.steps);
    assert!(api.config("pve1", 101).unwrap().is_empty());
}

#[tokio::test]
async fn slot_limit_is_checked() {
    let api = fake();
    {
        let mut vms = api.vms.lock().unwrap();
        let vm = vms.iter_mut().find(|v| v.vmid == 101).unwrap();
        for n in 0..5 {
            vm.config.insert(format!("usb{n}"), "spice".into());
        }
    }
    let inv = inv(&api).await;
    assert_eq!(inv.vm("pve1", 101).unwrap().usb_slots, 5, "no ostype: 5 slots");
    let dev = DeviceRef { spec: "host=0951:1666".into(), node: Some("pve1".into()), source: None };
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 101)), true).await;
    assert!(!r.ok);
    assert!(r.steps[0].message.contains("0 free USB slots"), "{:?}", r.steps);
    assert!(r.steps[0].message.contains("machine version 7.1"));

    api.vms.lock().unwrap().iter_mut().find(|v| v.vmid == 101).unwrap().config.insert("ostype".into(), "l26".into());
    let inv = inventory::fetch(&api).await.unwrap();
    assert_eq!(inv.vm("pve1", 101).unwrap().usb_slots, 14);
    let r = ops::move_device(&api, &inv, &dev, Some(&to("pve1", 101)), true).await;
    assert!(r.ok, "{:?}", r.steps);
    assert_eq!(api.config("pve1", 101).unwrap()["usb5"], "host=0951:1666");
}

#[test]
fn usb_slot_limits() {
    use inventory::usb_slot_limit as limit;
    assert_eq!(limit(None, Some("l26")), 14);
    assert_eq!(limit(Some("q35"), Some("win11")), 14);
    assert_eq!(limit(Some("pc-q35-7.1+pve0"), Some("win10")), 14);
    assert_eq!(limit(Some("type=pc-i440fx-8.1,viommu=virtio"), Some("l26")), 14);
    assert_eq!(limit(Some("pc-i440fx-6.2"), Some("l26")), 5);
    assert_eq!(limit(None, Some("win7")), 5);
    assert_eq!(limit(None, Some("other")), 5);
    assert_eq!(limit(None, None), 5);
}
