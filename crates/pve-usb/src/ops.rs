//! Moves USB entries between VMs.
//!
//! A move removes the device from every VM that holds it, then adds it to the
//! target VM in its lowest free `usbN` slot. "Holds" means the same spec, or a
//! different spec that points at the same physical device now (for example
//! `host=046d:c52b` on one VM and the port that device is in on another).
//!
//! Every move is checked before anything is written (`check`): the target
//! must be able to use the device, the device must be connected, the target
//! must have a free slot, and the user must be allowed to remove every entry
//! the move takes away. A group moves only if every device passes.
//!
//! Each write reads the VM config first and sends its `digest`, so Proxmox
//! refuses the write if someone else changed the VM in between. If a write
//! fails, the earlier steps are undone.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::Api;
use crate::error::{Error, Result};
use crate::inventory::{config_path, pending_path, slot_limit_from_config, slot_number, Inventory};
use crate::spec::{UsbSpec, UsbTarget};

/// Proxmox VE 8 allows `usb0` to `usb13`. Older versions allow `usb0` to `usb4`
/// and refuse a higher slot, which the user then sees as an error.
pub const MAX_USB_SLOTS: u32 = 14;

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VmRef {
    pub node: String,
    pub vmid: u32,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SlotRef {
    pub node: String,
    pub vmid: u32,
    pub slot: String,
}

/// A device to move: a spec, the node it belongs to (needed for host and port
/// specs), and the VM slot it was dragged from, if any.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRef {
    pub spec: String,
    pub node: Option<String>,
    pub source: Option<SlotRef>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub ok: bool,
    /// The change waits for a VM restart.
    pub pending: bool,
    pub message: String,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub ok: bool,
    pub steps: Vec<Step>,
}

impl Report {
    fn push(&mut self, ok: bool, pending: bool, message: String) {
        self.steps.push(Step { ok, pending, message });
    }

    fn fail(&mut self, message: String) {
        self.push(false, false, message);
    }

    fn finish(mut self) -> Self {
        self.ok = self.steps.iter().all(|s| s.ok);
        self
    }

    fn refuse(problems: Vec<String>, headline: Option<&str>) -> Self {
        let mut report = Report::default();
        if let Some(h) = headline {
            report.fail(h.to_string());
        }
        for p in problems {
            report.fail(p);
        }
        report.finish()
    }
}

/// Shown when a user other than root@pam would set or delete a host or port entry.
pub const ROOT_ONLY: &str =
    "Proxmox lets only root@pam, signed in with a password, attach or remove host and port devices. Use a resource mapping, or connect as root@pam.";

#[derive(Clone)]
struct Holder {
    vm: VmRef,
    slot: String,
    value: String,
    /// The same entry as the moved device (not only the same hardware).
    exact: bool,
}

/// What one device move does, worked out before any write.
struct Plan {
    spec: UsbSpec,
    label: String,
    /// Entries to remove, on any VM.
    remove: Vec<Holder>,
    /// The target already has this exact entry, so nothing is added.
    already: bool,
    /// Host devices the spec points at on the node where it ends up.
    phys: Vec<String>,
}

/// What one executed move changed, so a failed group can undo it.
struct Done {
    removed: Vec<Holder>,
    added: Option<(VmRef, String, String)>,
}

fn vm_name(inv: &Inventory, vm: &VmRef) -> String {
    match inv.vm(&vm.node, vm.vmid) {
        Some(v) => format!("{} ({})", v.name, v.vmid),
        None => format!("VM {}", vm.vmid),
    }
}

fn same_value(a: &str, b: &str) -> bool {
    UsbSpec::parse(a).to_config() == UsbSpec::parse(b).to_config()
}

/// Checks that `spec` can go to `target`. Host and port ids only work on their
/// own node. A mapping needs an entry for the target's node.
fn check_target(inv: &Inventory, spec: &UsbSpec, dev_node: Option<&str>, target: &VmRef, label: &str) -> Result<()> {
    if inv.vm(&target.node, target.vmid).is_none() {
        return Err(Error::Invalid(format!("VM {} is not on node {}. Refresh and try again.", target.vmid, target.node)));
    }
    if spec.node_bound() {
        let node = dev_node.ok_or_else(|| Error::Invalid(format!("{label}: the device's node is unknown.")))?;
        if node != target.node {
            return Err(Error::Invalid(format!(
                "{label} is on node {node}, but {} runs on node {}. Use a USB resource mapping to move devices between nodes.",
                vm_name(inv, target),
                target.node
            )));
        }
    }
    if let UsbTarget::Mapping { name } = &spec.target {
        let m = inv.mapping(name).ok_or_else(|| Error::Invalid(format!("The mapping {name} does not exist.")))?;
        if !m.entries.iter().any(|e| e.node == target.node) {
            return Err(Error::Invalid(format!("The mapping {name} has no device on node {}.", target.node)));
        }
    }
    Ok(())
}

/// Finds every entry the move must take away: the same entry anywhere, the
/// slot it was dragged from, and any entry that covers the same hardware.
/// One device is on one VM only.
fn plan(inv: &Inventory, dev: &DeviceRef, target: Option<&VmRef>) -> Plan {
    let spec = UsbSpec::parse(&dev.spec);
    let dev_node = dev.node.as_deref().or(dev.source.as_ref().map(|s| s.node.as_str()));
    let label = inv.describe(&spec, dev_node.or(target.map(|t| t.node.as_str())).unwrap_or("")).0;
    let owner = dev.source.as_ref().map(|s| format!("{}/{}/{}", s.node, s.vmid, s.slot)).unwrap_or_default();
    let identity = spec.identity(dev_node.unwrap_or(""), &owner);
    // Physical overlap is checked on the node where the device ends up.
    let phys = match (target, dev_node) {
        (Some(t), _) => inv.phys_for(&spec, &t.node),
        (None, Some(n)) => inv.phys_for(&spec, n),
        (None, None) => vec![],
    };

    let mut holders = vec![];
    for vm in &inv.vms {
        for u in vm.usb.iter().filter(|u| !u.removing) {
            let exact = u.identity == identity;
            let is_source = dev.source.as_ref().is_some_and(|s| s.vmid == vm.vmid && s.node == vm.node && s.slot == u.slot);
            let overlap = u.phys.iter().any(|p| phys.contains(p));
            if exact || is_source || overlap {
                holders.push(Holder { vm: VmRef { node: vm.node.clone(), vmid: vm.vmid }, slot: u.slot.clone(), value: u.value.clone(), exact: exact || is_source });
            }
        }
    }
    let keep = |h: &Holder| h.exact && Some(&h.vm) == target;
    let already = holders.iter().any(keep);
    let remove = holders.into_iter().filter(|h| !keep(h)).collect();
    Plan { spec, label, remove, already, phys }
}

/// Everything that stops one move, other than the slot count.
fn check(inv: &Inventory, dev: &DeviceRef, plan: &Plan, target: Option<&VmRef>, root: bool) -> Vec<String> {
    let mut out = vec![];
    let label = &plan.label;
    if let Some(t) = target {
        let dev_node = dev.node.as_deref().or(dev.source.as_ref().map(|s| s.node.as_str()));
        if let Err(e) = check_target(inv, &plan.spec, dev_node, t, label) {
            return vec![e.to_string()];
        }
        if !root && plan.spec.node_bound() {
            return vec![format!("{label}: {ROOT_ONLY}")];
        }
        // A device that is not connected cannot be passed through.
        let listed = inv.node(&t.node).is_some_and(|n| n.usb_listed);
        if listed && !plan.already && plan.phys.is_empty() {
            match &plan.spec.target {
                UsbTarget::Device { .. } => out.push(format!("{label} is not connected to node {}.", t.node)),
                UsbTarget::Port { path } => out.push(format!("Nothing is connected to port {path} on node {}.", t.node)),
                UsbTarget::Mapping { name } => out.push(format!("No device of the mapping {name} is connected to node {}.", t.node)),
                _ => {}
            }
        }
    }
    // Proxmox lets only root@pam delete a host or port entry.
    if !root {
        for h in plan.remove.iter().filter(|h| UsbSpec::parse(&h.value).node_bound()) {
            out.push(format!(
                "{label} is also attached to {} as {} ({}). Only root@pam, signed in with a password, can remove it.",
                vm_name(inv, &h.vm),
                h.value,
                h.slot
            ));
        }
    }
    out
}

/// Checks that `target` has a free slot for each device that is added.
fn check_slots(inv: &Inventory, target: &VmRef, plans: &[&Plan]) -> Option<String> {
    let vm = inv.vm(&target.node, target.vmid)?;
    let freed: Vec<&str> = plans.iter().flat_map(|p| p.remove.iter()).filter(|h| &h.vm == target).map(|h| h.slot.as_str()).collect();
    let used: Vec<u32> = vm.usb.iter().filter(|u| !u.removing && !freed.contains(&u.slot.as_str())).map(|u| slot_number(&u.slot)).collect();
    let free = (0..vm.usb_slots).filter(|n| !used.contains(n)).count();
    let needed = plans.iter().filter(|p| !p.already).count();
    if needed <= free {
        return None;
    }
    let mut msg = format!(
        "{} has {free} free USB {} and needs {needed}.",
        vm_name(inv, target),
        if free == 1 { "slot" } else { "slots" }
    );
    if vm.usb_slots < MAX_USB_SLOTS {
        msg.push_str(" Slots from usb5 need machine version 7.1 or later and OS type Linux or Windows 8 or later.");
    }
    Some(msg)
}

async fn read_config<A: Api>(api: &A, vm: &VmRef) -> Result<(Value, String)> {
    let cfg = api.get(&config_path(&vm.node, vm.vmid), &[]).await?;
    let digest = cfg["digest"].as_str().unwrap_or_default().to_string();
    Ok((cfg, digest))
}

async fn write_config<A: Api>(api: &A, vm: &VmRef, mut form: Vec<(&str, String)>, digest: String) -> Result<()> {
    if !digest.is_empty() {
        form.push(("digest", digest));
    }
    api.put(&config_path(&vm.node, vm.vmid), &form).await.map(|_| ())
}

/// True if the slot still has a change that waits for a VM restart.
async fn is_pending<A: Api>(api: &A, vm: &VmRef, slot: &str) -> bool {
    let Ok(list) = api.get(&pending_path(&vm.node, vm.vmid), &[]).await else { return false };
    list.as_array().into_iter().flatten().any(|i| {
        i["key"].as_str() == Some(slot) && (i.get("pending").is_some_and(|p| !p.is_null()) || i.get("delete").is_some_and(|d| !d.is_null()))
    })
}

/// Removes `slot` from a VM if it still holds `expected`. Returns false if the
/// slot was already empty.
async fn remove_slot<A: Api>(api: &A, vm: &VmRef, slot: &str, expected: &str) -> Result<bool> {
    let (cfg, digest) = read_config(api, vm).await?;
    match cfg[slot].as_str() {
        None => Ok(false),
        Some(v) if same_value(v, expected) => {
            write_config(api, vm, vec![("delete", slot.to_string())], digest).await?;
            Ok(true)
        }
        Some(_) => Err(Error::Invalid(format!("{slot} changed since the last refresh. Refresh and try again."))),
    }
}

/// Adds `value` to the lowest free slot the VM can use (or to `slot`).
/// Returns the slot used.
async fn add_value<A: Api>(api: &A, vm: &VmRef, value: &str, slot: Option<&str>) -> Result<String> {
    let (cfg, digest) = read_config(api, vm).await?;
    let slot = match slot {
        Some(s) => s.to_string(),
        None => (0..slot_limit_from_config(&cfg))
            .map(|n| format!("usb{n}"))
            .find(|k| cfg.get(k).is_none_or(Value::is_null))
            .ok_or_else(|| Error::Invalid("The VM has no free USB slot.".into()))?,
    };
    write_config(api, vm, vec![(slot.as_str(), value.to_string())], digest).await?;
    Ok(slot)
}

/// Writes one checked plan. On failure it puts back what it removed and
/// returns None.
async fn execute<A: Api>(api: &A, inv: &Inventory, plan: Plan, target: Option<&VmRef>, report: &mut Report) -> Option<Done> {
    let label = &plan.label;
    let mut removed: Vec<Holder> = vec![];
    for h in &plan.remove {
        match remove_slot(api, &h.vm, &h.slot, &h.value).await {
            Ok(true) => {
                let pending = is_pending(api, &h.vm, &h.slot).await;
                let msg = format!("Removed {label} from {} ({})", vm_name(inv, &h.vm), h.slot);
                report.push(true, pending, if pending { format!("{msg}. The VM releases it when it restarts.") } else { msg });
                removed.push(h.clone());
            }
            Ok(false) => {}
            Err(e) => {
                report.fail(format!("Could not remove {label} from {}: {e}", vm_name(inv, &h.vm)));
                restore(api, inv, &removed, report).await;
                return None;
            }
        }
    }

    let mut added = None;
    match target {
        Some(t) if plan.already => {
            if removed.is_empty() {
                report.push(true, false, format!("{label} is already on {}.", vm_name(inv, t)));
            }
        }
        Some(t) => {
            let value = plan.spec.to_config();
            match add_value(api, t, &value, None).await {
                Ok(slot) => {
                    let pending = is_pending(api, t, &slot).await;
                    let msg = format!("Added {label} to {} as {slot}", vm_name(inv, t));
                    report.push(true, pending, if pending { format!("{msg}. It connects when the VM restarts.") } else { msg });
                    added = Some((t.clone(), slot, value));
                }
                Err(e) => {
                    report.fail(format!("Could not add {label} to {}: {e}", vm_name(inv, t)));
                    restore(api, inv, &removed, report).await;
                    return None;
                }
            }
        }
        None if plan.remove.is_empty() => report.push(true, false, format!("{label} is not attached to a VM.")),
        None => {}
    }
    Some(Done { removed, added })
}

/// Puts removed entries back after a failed move.
async fn restore<A: Api>(api: &A, inv: &Inventory, removed: &[Holder], report: &mut Report) {
    for h in removed {
        match add_value(api, &h.vm, &h.value, Some(&h.slot)).await {
            Ok(_) => report.push(true, false, format!("Put {} back on {} ({})", h.value, vm_name(inv, &h.vm), h.slot)),
            Err(e) => report.fail(format!("Could not put {} back on {} ({}): {e}", h.value, vm_name(inv, &h.vm), h.slot)),
        }
    }
}

/// Undoes executed moves, newest first.
async fn undo<A: Api>(api: &A, inv: &Inventory, done: &[Done], report: &mut Report) {
    for d in done.iter().rev() {
        if let Some((vm, slot, value)) = &d.added {
            match remove_slot(api, vm, slot, value).await {
                Ok(_) => report.push(true, false, format!("Took {value} off {} ({slot}) again", vm_name(inv, vm))),
                Err(e) => report.fail(format!("Could not take {value} off {} ({slot}): {e}", vm_name(inv, vm))),
            }
        }
        restore(api, inv, &d.removed, report).await;
    }
}

/// Moves a device to `target`, or removes it from every VM if `target` is None.
/// `root` is a root@pam password session. Nothing is written if a check fails.
pub async fn move_device<A: Api>(api: &A, inv: &Inventory, dev: &DeviceRef, target: Option<&VmRef>, root: bool) -> Report {
    let p = plan(inv, dev, target);
    let mut problems = check(inv, dev, &p, target, root);
    if let (Some(t), true) = (target, problems.is_empty()) {
        problems.extend(check_slots(inv, t, &[&p]));
    }
    if !problems.is_empty() {
        return Report::refuse(problems, None);
    }
    let mut report = Report::default();
    execute(api, inv, p, target, &mut report).await;
    report.finish()
}

/// Removes one entry from one VM.
pub async fn detach<A: Api>(api: &A, inv: &Inventory, slot: &SlotRef, root: bool) -> Report {
    let mut report = Report::default();
    let vm = VmRef { node: slot.node.clone(), vmid: slot.vmid };
    let entry = inv.vm(&slot.node, slot.vmid).and_then(|v| v.usb.iter().find(|u| u.slot == slot.slot));
    let Some(entry) = entry else {
        report.fail(format!("{} has no {}. Refresh and try again.", vm_name(inv, &vm), slot.slot));
        return report.finish();
    };
    if !root && UsbSpec::parse(&entry.value).node_bound() {
        return Report::refuse(vec![format!("{}: {ROOT_ONLY}", entry.label)], None);
    }
    match remove_slot(api, &vm, &slot.slot, &entry.value).await {
        Ok(_) => {
            let pending = is_pending(api, &vm, &slot.slot).await;
            let msg = format!("Removed {} from {}", entry.label, vm_name(inv, &vm));
            report.push(true, pending, if pending { format!("{msg}. The VM releases it when it restarts.") } else { msg });
        }
        Err(e) => report.fail(format!("Could not remove {} from {}: {e}", entry.label, vm_name(inv, &vm))),
    }
    report.finish()
}

/// Moves every device of a group to `target`, or removes them all when
/// `target` is None. All or nothing: if one device fails a check, nothing is
/// written, and if a write fails, the moves already made are undone.
pub async fn apply_group<A: Api>(api: &A, inv: &Inventory, devices: &[DeviceRef], target: Option<&VmRef>, root: bool) -> Report {
    if devices.is_empty() {
        return Report::refuse(vec!["The group is empty.".into()], None);
    }
    let plans: Vec<Plan> = devices.iter().map(|d| plan(inv, d, target)).collect();
    let mut problems: Vec<String> = devices.iter().zip(&plans).flat_map(|(d, p)| check(inv, d, p, target, root)).collect();
    if let Some(t) = target {
        // Two items that are the same hardware would give the VM one device twice.
        for (i, a) in plans.iter().enumerate() {
            for b in &plans[i + 1..] {
                if a.phys.iter().any(|k| b.phys.contains(k)) {
                    problems.push(format!("{} and {} are the same device. A VM cannot use it twice: remove one from the group.", a.label, b.label));
                }
            }
        }
        if problems.is_empty() {
            problems.extend(check_slots(inv, t, &plans.iter().collect::<Vec<_>>()));
        }
    }
    if !problems.is_empty() {
        let what = match target {
            Some(t) => format!("The group cannot move to {}. Nothing changed.", vm_name(inv, t)),
            None => "The group cannot be released. Nothing changed.".into(),
        };
        return Report::refuse(problems, Some(&what));
    }

    let mut report = Report::default();
    let mut done = vec![];
    for p in plans {
        match execute(api, inv, p, target, &mut report).await {
            Some(d) => done.push(d),
            None => {
                if !done.is_empty() {
                    report.push(true, false, "Undoing the earlier moves of this group.".into());
                    undo(api, inv, &done, &mut report).await;
                }
                break;
            }
        }
    }
    report.finish()
}
