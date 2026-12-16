// Rules the board uses to show where an item can drop. They repeat the checks
// in crates/pve-usb/src/ops.rs (plan, check, check_slots, apply_group), which
// run again before any change. Keep the two in step.
import { specKind, type Group, type GroupItem, type Inventory, type Vm, type VmUsb } from './api'
import type { DragItem } from './drag'

/** Shown when a user other than root@pam tries a host or port device. */
export const ROOT_ONLY =
  'Proxmox lets only root@pam, signed in with a password, attach or remove host and port devices. Use a resource mapping, or connect as root@pam.'

/** The short form, for each VM card. */
export const ROOT_ONLY_SHORT = 'Only root@pam with a password can attach host and port devices.'

/** Proxmox VE 8 allows usb0 to usb13. */
export const MAX_USB_SLOTS = 14

/** True for a value that only root@pam may set or delete (qemu-server check_usb_perm). */
export function rootOnly(spec: string): boolean {
  const kind = specKind(spec)
  return kind === 'host' || kind === 'port'
}

/** The part after `host=` or `mapping=`, without options. */
function target(spec: string): string {
  const first = spec.split(',')[0].trim()
  const eq = first.indexOf('=')
  return eq >= 0 ? first.slice(eq + 1) : first
}

function hex4(s: string): string {
  return s.replace(/^0x/i, '').toLowerCase().padStart(4, '0')
}

/** Keys of the host devices on `node` that `spec` points at now (inventory.rs phys_for). */
export function physFor(spec: string, node: string, inv: Inventory): string[] {
  const onNode = inv.devices.filter((d) => d.node === node)
  switch (specKind(spec)) {
    case 'host': {
      const [v, p] = target(spec).split(':').map(hex4)
      return onNode.filter((d) => !d.hub && d.vendor === v && d.product === p).map((d) => d.key)
    }
    case 'port':
      return onNode.filter((d) => d.port === target(spec)).map((d) => d.key)
    case 'mapping': {
      const m = inv.mappings.find((x) => x.id === target(spec))
      return m ? m.devices.filter((k) => k.startsWith(`${node}/`)) : []
    }
    default:
      return []
  }
}

/** Two entries with the same identity are the same device (spec.rs identity). */
function identity(spec: string, node: string, owner: string): string {
  switch (specKind(spec)) {
    case 'host': {
      const [v, p] = target(spec).split(':').map(hex4)
      return `host:${node}:${v}:${p}`
    }
    case 'port':
      return `port:${node}:${target(spec)}`
    case 'mapping':
      return `mapping:${target(spec)}`
    default:
      return `slot:${owner}`
  }
}

/** A device to move: from a drag, or from a group. */
export interface Want {
  spec: string
  node: string | null
  source: { node: string; vmid: number; slot: string } | null
  label: string
}

export function wantOf(item: Extract<DragItem, { type: 'device' | 'entry' }>): Want {
  return item.type === 'entry'
    ? { spec: item.spec, node: item.node, source: { node: item.node, vmid: item.vmid, slot: item.slot }, label: item.label }
    : { spec: item.spec, node: item.node, source: null, label: item.label }
}

export function wantOfItem(item: GroupItem): Want {
  return { spec: item.spec, node: item.node ?? null, source: null, label: item.label }
}

export interface Plan {
  want: Want
  /** Entries the move takes away, on any VM. */
  remove: { vm: Vm; entry: VmUsb }[]
  /** The target already has this exact entry. */
  already: boolean
  /** Host devices the spec points at on the node where it ends up. */
  phys: string[]
}

/** Every entry the move takes away: one device is on one VM only. */
export function planMove(want: Want, to: Vm | null, inv: Inventory): Plan {
  const devNode = want.node ?? want.source?.node ?? null
  const owner = want.source ? `${want.source.node}/${want.source.vmid}/${want.source.slot}` : ''
  const id = identity(want.spec, devNode ?? '', owner)
  const where = to?.node ?? devNode
  const phys = where ? physFor(want.spec, where, inv) : []
  const remove: Plan['remove'] = []
  let already = false
  for (const vm of inv.vms) {
    for (const entry of vm.usb) {
      if (entry.removing) continue
      const isSource = want.source !== null && want.source.node === vm.node && want.source.vmid === vm.vmid && want.source.slot === entry.slot
      const exact = entry.identity === id || isSource
      if (!exact && !entry.phys.some((k) => phys.includes(k))) continue
      if (exact && to && vm.node === to.node && vm.vmid === to.vmid) already = true
      else remove.push({ vm, entry })
    }
  }
  return { want, remove, already, phys }
}

/** Everything that stops one move, other than the slot count (ops.rs check). */
export function moveProblems(plan: Plan, to: Vm | null, inv: Inventory, root: boolean): string[] {
  const { want } = plan
  const kind = specKind(want.spec)
  if (to) {
    const devNode = want.node ?? want.source?.node ?? null
    if ((kind === 'host' || kind === 'port') && devNode && devNode !== to.node) {
      return [`${want.label} is on node ${devNode}. Use a resource mapping to move it to ${to.node}.`]
    }
    if (kind === 'mapping') {
      const m = inv.mappings.find((x) => x.id === target(want.spec))
      if (!m) return [`The mapping ${target(want.spec)} does not exist.`]
      if (!m.entries.some((e) => e.node === to.node)) return [`The mapping ${m.id} has no device on node ${to.node}.`]
    }
    if (!root && rootOnly(want.spec)) return [ROOT_ONLY_SHORT]
    const listed = inv.nodes.find((n) => n.name === to.node)?.usbListed ?? false
    if (listed && !plan.already && plan.phys.length === 0) {
      if (kind === 'host') return [`${want.label} is not connected to node ${to.node}.`]
      if (kind === 'port') return [`Nothing is connected to port ${target(want.spec)} on node ${to.node}.`]
      if (kind === 'mapping') return [`No device of the mapping ${target(want.spec)} is connected to node ${to.node}.`]
    }
  }
  if (!root) {
    const hostHeld = plan.remove.find((r) => rootOnly(r.entry.value))
    if (hostHeld) return [`${want.label} is also attached to ${hostHeld.vm.name} as a host or port device. Only root@pam can remove it.`]
  }
  return []
}

/** Null if `to` has a free slot for each device that is added (ops.rs check_slots). */
export function slotProblem(to: Vm, plans: Plan[]): string | null {
  const freed = plans.flatMap((p) => p.remove).filter((r) => r.vm.node === to.node && r.vm.vmid === to.vmid).map((r) => r.entry.slot)
  const used = to.usb.filter((u) => !u.removing && !freed.includes(u.slot)).map((u) => Number(u.slot.slice(3)))
  let free = 0
  for (let n = 0; n < to.usbSlots; n++) if (!used.includes(n)) free++
  const needed = plans.filter((p) => !p.already).length
  if (needed <= free) return null
  const msg = `${to.name} has ${free} free USB ${free === 1 ? 'slot' : 'slots'} and needs ${needed}.`
  return to.usbSlots < MAX_USB_SLOTS ? `${msg} Slots from usb5 need machine 7.1 or later and a Linux or Windows 8+ OS type.` : msg
}

/** All problems with moving these devices together; empty if the move can go ahead. */
export function groupProblems(wants: Want[], to: Vm | null, inv: Inventory, root: boolean): string[] {
  if (wants.length === 0) return ['The group is empty.']
  const plans = wants.map((w) => planMove(w, to, inv))
  const out = plans.flatMap((p) => moveProblems(p, to, inv, root))
  if (to) {
    for (let i = 0; i < plans.length; i++) {
      for (let j = i + 1; j < plans.length; j++) {
        if (plans[i].phys.some((k) => plans[j].phys.includes(k))) {
          out.push(`${plans[i].want.label} and ${plans[j].want.label} are the same device.`)
        }
      }
    }
    if (out.length === 0) {
      const s = slotProblem(to, plans)
      if (s) out.push(s)
    }
  }
  return out
}

/** A group as a VM shows it. */
export interface GroupOnVm {
  group: Group
  /** Every device of the group is on the VM. */
  full: boolean
  /** The VM slots that hold the group's devices. */
  slots: string[]
  /** Group devices that are not on the VM. */
  missing: GroupItem[]
}

/**
 * How `vm` shows `group`: null if not at all. A VM shows a group when all of
 * its devices are there, or when the group was moved to it (`assigned`) even
 * if some devices did not arrive.
 */
export function groupOnVmState(group: Group, vm: Vm, assigned: boolean): GroupOnVm | null {
  if (group.items.length === 0) return null
  const slots: string[] = []
  const missing: GroupItem[] = []
  for (const item of group.items) {
    const id = identity(item.spec, item.node ?? vm.node, '')
    const entry = vm.usb.find((u) => !u.removing && u.identity === id)
    if (entry) slots.push(entry.slot)
    else missing.push(item)
  }
  const full = missing.length === 0
  return full || assigned ? { group, full, slots, missing } : null
}

/** True if a group item and a device are the same entry (same identity). */
export function isGroupItem(item: GroupItem, device: { spec: string; node: string | null }): boolean {
  return identity(item.spec, item.node ?? '', '') === identity(device.spec, device.node ?? '', '')
}

/** True if every device of the group is on `vm` now. */
export function groupOnVm(group: Group, vm: Vm, inv: Inventory): boolean {
  return group.items.length > 0 && group.items.every((i) => planMove(wantOfItem(i), vm, inv).already)
}

/** 'same' if the item is already on this VM, else the first problem, or null if it can drop. */
export function dropReason(item: DragItem, vm: Vm, inv: Inventory, groups: Group[], root: boolean): string | null {
  // A dragged VM goes to Hidden, not onto another VM.
  if (item.type === 'vm') return 'same'
  if (item.type === 'group') {
    const g = groups.find((x) => x.id === item.id)
    if (!g) return 'This group is no longer saved.'
    if (groupOnVm(g, vm, inv)) return 'same'
    const problems = groupProblems(g.items.map(wantOfItem), vm, inv, root)
    return problems.length ? `${g.name}: ${problems[0]}${problems.length > 1 ? ` (and ${problems.length - 1} more)` : ''}` : null
  }
  if (item.type === 'entry' && item.vmid === vm.vmid && item.node === vm.node) return 'same'
  const plan = planMove(wantOf(item), vm, inv)
  return moveProblems(plan, vm, inv, root)[0] ?? slotProblem(vm, [plan])
}

/** All the host devices a group item can point at, on any node. */
function physAnywhere(item: { spec: string; node?: string | null }, inv: Inventory): string[] {
  if (item.node) return physFor(item.spec, item.node, inv)
  if (specKind(item.spec) === 'mapping') return inv.mappings.find((m) => m.id === target(item.spec))?.devices ?? []
  return []
}

/** The group item that is the same device as `item`, if the group has one. */
export function sameDeviceIn(group: Group, item: { spec: string; node?: string | null }, inv: Inventory): GroupItem | undefined {
  const mine = physAnywhere(item, inv)
  return group.items.find(
    (i) =>
      (target(i.spec) === target(item.spec) && specKind(i.spec) === specKind(item.spec) && (i.node ?? null) === (item.node ?? null)) ||
      physAnywhere(i, inv).some((k) => mine.includes(k))
  )
}

export interface Use {
  vm: Vm
  entry: VmUsb
}

/** For each host device key and each entry identity, the VMs that use it. */
export function usageIndex(inv: Inventory): Map<string, Use[]> {
  const index = new Map<string, Use[]>()
  const add = (key: string, use: Use): void => {
    const list = index.get(key) ?? []
    if (!list.some((u) => u.vm.vmid === use.vm.vmid && u.vm.node === use.vm.node)) list.push(use)
    index.set(key, list)
  }
  for (const vm of inv.vms) {
    for (const entry of vm.usb) {
      if (entry.removing) continue
      add(entry.identity, { vm, entry })
      for (const key of entry.phys) add(key, { vm, entry })
    }
  }
  return index
}

/** The node a group item needs: host and port specs only work on their own node. */
export function itemNode(spec: string, node: string): string | null {
  return rootOnly(spec) ? node : null
}
