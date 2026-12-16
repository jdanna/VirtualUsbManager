// A fake backend for working on the UI in a plain browser: `npm run dev:mock`.
// It loads only when VITE_MOCK is set, so release builds do not contain it.
// The real rules are in crates/pve-usb; this copies only enough of them to
// make the board behave.
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks'
import type { Config, Group, HostDevice, Inventory, Mapping, Profile, Report, Vm, VmUsb } from '../api'
import { specKind } from '../api'
import { groupProblems, rootOnly, wantOfItem, type Want } from '../board'

type RawVm = { vmid: number; node: string; name: string; status: string; usb: Record<string, string>; slots?: number }

/** The user of the mock session: p2 is an API token, which is not root. */
let mockUser = 'root@pam'

const dev = (node: string, bus: number, port: string, vendor: string, product: string, name: string, hub = false): HostDevice => ({
  key: `${node}/${bus}-${port}`,
  node,
  bus,
  devnum: 2,
  port: `${bus}-${port}`,
  vendor,
  product,
  name,
  manufacturer: null,
  serial: null,
  speed: '480',
  hub,
  label: name
})

const devices: HostDevice[] = [
  dev('pve1', 1, '2', '046d', 'c52b', 'Logitech Unifying Receiver'),
  dev('pve1', 1, '3', '3434', '0281', 'Keychron Q1'),
  dev('pve1', 1, '4', '05e3', '0610', 'USB2.0 Hub', true),
  dev('pve1', 1, '4.2', '1050', '0407', 'YubiKey OTP+FIDO+CCID'),
  dev('pve1', 2, '1', '0951', '1666', 'Kingston DataTraveler 3.0'),
  dev('pve1', 2, '2', '0951', '1666', 'Kingston DataTraveler 3.0'),
  dev('pve2', 3, '1', '10c4', 'ea60', 'Sonoff Zigbee 3.0 Dongle'),
  dev('pve2', 3, '2', '0fd9', '0080', 'Elgato Stream Deck MK.2')
]

const mappings: Mapping[] = [
  { id: 'desk-keyboard', description: 'Keychron on the desk hub', entries: [{ node: 'pve1', vendor: '3434', product: '0281', path: '1-3' }], devices: [] },
  { id: 'zigbee', description: 'Zigbee coordinator', entries: [{ node: 'pve2', vendor: '10c4', product: 'ea60' }], devices: [] },
  { id: 'label-printer', description: 'Brother label printer', entries: [{ node: 'pve1', vendor: '04f9', product: '209b' }], devices: [] },
  {
    id: 'streamdeck',
    description: null,
    entries: [
      { node: 'pve1', vendor: '0fd9', product: '0080' },
      { node: 'pve2', vendor: '0fd9', product: '0080' }
    ],
    devices: []
  }
]

const vms: RawVm[] = [
  { vmid: 100, node: 'pve1', name: 'win11-gaming', status: 'running', usb: { usb0: 'host=046d:c52b', usb1: 'mapping=desk-keyboard' } },
  { vmid: 101, node: 'pve1', name: 'ubuntu-dev', status: 'running', usb: {} },
  { vmid: 102, node: 'pve1', name: 'macos-sonoma', status: 'stopped', usb: { usb0: 'host=1-4.2,usb3=1' }, slots: 5 },
  { vmid: 103, node: 'pve1', name: 'win7-legacy', status: 'running', usb: { usb0: 'spice', usb1: 'spice', usb2: 'spice', usb3: 'spice', usb4: 'spice' }, slots: 5 },
  { vmid: 200, node: 'pve2', name: 'home-assistant', status: 'running', usb: { usb0: 'mapping=zigbee' } },
  { vmid: 201, node: 'pve2', name: 'obs-stream', status: 'stopped', usb: { usb0: 'host=0fd9:0080', usb1: 'spice' } }
]

let config: Config = {
  profiles: [
    { id: 'p1', name: 'Home lab', url: 'https://pve1.lan:8006/', auth: 'password', user: 'root@pam', tokenId: null, fingerprint: 'AB:CD', remember: true },
    { id: 'p2', name: 'Home lab (token)', url: 'https://pve1.lan:8006/', auth: 'token', user: 'root@pam', tokenId: 'usb-manager', fingerprint: null, remember: true }
  ],
  groups: [
    {
      id: 'g1',
      profileId: 'p1',
      name: 'Desk set',
      items: [
        { spec: 'host=046d:c52b', node: 'pve1', label: 'Logitech Unifying Receiver' },
        { spec: 'mapping=desk-keyboard', node: null, label: 'desk-keyboard' }
      ]
    },
    {
      id: 'g2',
      profileId: 'p1',
      name: 'Mac kit',
      items: [
        { spec: 'host=1050:0407', node: 'pve1', label: 'YubiKey OTP+FIDO+CCID' },
        { spec: 'host=0951:1666', node: 'pve1', label: 'Kingston DataTraveler 3.0' },
        { spec: 'host=3434:0281', node: 'pve1', label: 'Keychron Q1' }
      ]
    }
  ],
  settings: { refreshSecs: 0, lastProfile: null }
}

function phys(spec: string, node: string): string[] {
  const first = spec.split(',')[0]
  const kind = specKind(spec)
  const onNode = devices.filter((d) => d.node === node)
  if (kind === 'host') {
    const [v, p] = first.replace('host=', '').split(':')
    return onNode.filter((d) => !d.hub && d.vendor === v && d.product === p).map((d) => d.key)
  }
  if (kind === 'port') return onNode.filter((d) => d.port === first.replace('host=', '')).map((d) => d.key)
  if (kind === 'mapping') {
    const m = mappings.find((x) => x.id === first.replace('mapping=', ''))
    return onNode
      .filter((d) => m?.entries.some((e) => e.node === d.node && e.vendor === d.vendor && e.product === d.product && (!e.path || e.path === d.port)))
      .map((d) => d.key)
  }
  return []
}

function identity(spec: string, node: string, owner: string): string {
  const first = spec.split(',')[0]
  const kind = specKind(spec)
  if (kind === 'host') return `host:${node}:${first.replace('host=', '')}`
  if (kind === 'port') return `port:${node}:${first.replace('host=', '')}`
  if (kind === 'mapping') return `mapping:${first.replace('mapping=', '')}`
  return `slot:${owner}`
}

function entry(vm: RawVm, slot: string, value: string): VmUsb {
  const kind = specKind(value)
  const p = phys(value, vm.node)
  const name = devices.find((d) => d.key === p[0])?.label
  const first = value.split(',')[0]
  const [label, detail] =
    kind === 'host'
      ? [name ?? `Device ${first.slice(5)}`, first.slice(5)]
      : kind === 'port'
        ? [`Port ${first.slice(5)}`, name ?? 'Nothing connected']
        : kind === 'mapping'
          ? [first.slice(8), mappings.find((m) => m.id === first.slice(8))?.description ?? name ?? 'Resource mapping']
          : ['SPICE redirect', 'USB from the SPICE client']
  return { slot, value, current: null, pending: false, removing: false, kind, identity: identity(value, vm.node, `${vm.node}/${vm.vmid}/${slot}`), label, detail, phys: p }
}

function inventory(): Inventory {
  for (const m of mappings) m.devices = m.entries.flatMap((e) => phys(`mapping=${m.id}`, e.node))
  const out: Vm[] = vms.map((vm) => ({
    vmid: vm.vmid,
    node: vm.node,
    name: vm.name,
    status: vm.status,
    lock: null,
    usbSlots: vm.slots ?? 14,
    usb: Object.entries(vm.usb)
      .sort(([a], [b]) => Number(a.slice(3)) - Number(b.slice(3)))
      .map(([slot, value]) => entry(vm, slot, value))
  }))
  return { cluster: 'homelab', nodes: [{ name: 'pve1', online: true, usbListed: true }, { name: 'pve2', online: true, usbListed: true }], vms: out, devices, mappings, warnings: [] }
}

function moveOne(spec: string, node: string | null, source: { node: string; vmid: number; slot: string } | null, target: { node: string; vmid: number } | null): Report['steps'] {
  const steps: Report['steps'] = []
  const devNode = node ?? source?.node ?? ''
  const kind = specKind(spec)
  const t = target ? vms.find((v) => v.vmid === target.vmid && v.node === target.node) : null
  if (t && (kind === 'host' || kind === 'port') && devNode !== t.node) {
    return [{ ok: false, pending: false, message: `This device is on node ${devNode}, but ${t.name} runs on node ${t.node}.` }]
  }
  const id = identity(spec, devNode, source ? `${source.node}/${source.vmid}/${source.slot}` : '')
  const p = phys(spec, t?.node ?? devNode)
  let already = false
  for (const vm of vms) {
    for (const [slot, value] of Object.entries(vm.usb)) {
      const e = entry(vm, slot, value)
      const isSource = source && source.vmid === vm.vmid && source.slot === slot
      if (e.identity === id || isSource || e.phys.some((k) => p.includes(k))) {
        if (t === vm && (e.identity === id || isSource)) {
          already = true
          continue
        }
        delete vm.usb[slot]
        steps.push({ ok: true, pending: vm.status === 'running' && vm.vmid === 102, message: `Removed ${e.label} from ${vm.name} (${vm.vmid}) (${slot})` })
      }
    }
  }
  if (t && !already) {
    const slot = Array.from({ length: t.slots ?? 14 }, (_, i) => `usb${i}`).find((s) => !(s in t.usb))!
    t.usb[slot] = spec
    steps.push({ ok: true, pending: false, message: `Added ${entry(t, slot, spec).label} to ${t.name} (${t.vmid}) as ${slot}` })
  }
  return steps
}

function report(steps: Report['steps']): Report {
  return { ok: steps.every((s) => s.ok), steps }
}

/** The same checks the Rust side makes before a change (board.ts mirrors ops.rs). */
function refused(wants: Want[], target: { node: string; vmid: number } | null, group: boolean): Report | null {
  const inv = inventory()
  const to = target ? inv.vms.find((v) => v.node === target.node && v.vmid === target.vmid) ?? null : null
  const problems = groupProblems(wants, to, inv, mockUser === 'root@pam')
  if (problems.length === 0) return null
  const head = group ? [{ ok: false, pending: false, message: `The group cannot move${to ? ` to ${to.name} (${to.vmid})` : ''}. Nothing changed.` }] : []
  return report([...head, ...problems.map((message) => ({ ok: false, pending: false, message }))])
}

const delay = (ms: number) => new Promise((r) => setTimeout(r, ms))

mockWindows('main')
mockIPC(async (cmd, args) => {
  const a = (args ?? {}) as Record<string, any>
  await delay(cmd === 'get_inventory' ? 150 : 350)
  switch (cmd) {
    case 'load_config':
      return config
    case 'save_profile': {
      const p = a.profile as Profile
      config = { ...config, profiles: [...config.profiles.filter((x) => x.id !== p.id), p] }
      return config
    }
    case 'delete_profile':
      config = { ...config, profiles: config.profiles.filter((x) => x.id !== a.id) }
      return config
    case 'has_secret':
      return true
    case 'connect':
      mockUser = a.profileId === 'p2' ? 'root@pam!usb-manager' : 'root@pam'
      return {
        profileId: a.profileId,
        user: a.profileId === 'p2' ? 'root@pam!usb-manager' : 'root@pam',
        server: 'https://pve1.lan:8006/'
      }
    case 'disconnect':
      return null
    case 'get_inventory':
      return inventory()
    case 'move_device': {
      const want: Want = { spec: a.device.spec, node: a.device.node ?? null, source: a.device.source ?? null, label: a.device.spec }
      return refused([want], a.target, false) ?? report(moveOne(a.device.spec, a.device.node ?? null, a.device.source ?? null, a.target))
    }
    case 'detach': {
      const vm = vms.find((v) => v.vmid === a.slot.vmid)!
      const e = entry(vm, a.slot.slot, vm.usb[a.slot.slot])
      if (mockUser !== 'root@pam' && rootOnly(e.value)) return report([{ ok: false, pending: false, message: 'Only root@pam can remove host and port devices.' }])
      delete vm.usb[a.slot.slot]
      return report([{ ok: true, pending: false, message: `Removed ${e.label} from ${vm.name} (${vm.vmid})` }])
    }
    case 'apply_group': {
      const g = config.groups.find((x) => x.id === a.groupId)!
      const no = refused(g.items.map(wantOfItem), a.target, true)
      if (no) return no
      return report(g.items.flatMap((i) => moveOne(i.spec, i.node ?? null, null, a.target)))
    }
    case 'save_group': {
      const g = a.group as Group
      const exists = config.groups.some((x) => x.id === g.id)
      config = { ...config, groups: exists ? config.groups.map((x) => (x.id === g.id ? g : x)) : [...config.groups, g] }
      return config
    }
    case 'delete_group':
      config = { ...config, groups: config.groups.filter((x) => x.id !== a.id) }
      return config
    case 'save_settings':
      config = { ...config, settings: { ...config.settings, ...a.settings } }
      return config
    case 'plugin:app|version':
      return '1.0.2'
    default:
      throw { kind: 'invalid', message: `mock: no handler for ${cmd}` }
  }
})
