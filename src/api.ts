// Types and calls for the Rust commands in src-tauri/src/lib.rs. The Rust
// structs are the source of truth (crates/pve-usb): keep these in step.
import { invoke } from '@tauri-apps/api/core'

export type AuthKind = 'token' | 'password'

export interface Profile {
  id: string
  name: string
  url: string
  auth: AuthKind
  user: string
  tokenId?: string | null
  fingerprint?: string | null
  remember: boolean
}

export interface GroupItem {
  spec: string
  node?: string | null
  label: string
}

export interface Group {
  id: string
  profileId: string
  name: string
  items: GroupItem[]
}

export interface Settings {
  refreshSecs: number
  lastProfile?: string | null
}

export interface Config {
  profiles: Profile[]
  groups: Group[]
  settings: Settings
}

export interface SessionInfo {
  profileId: string
  user: string
  server: string
}

export type UsbKind = 'host' | 'port' | 'mapping' | 'spice' | 'other'

export interface VmUsb {
  slot: string
  value: string
  current?: string | null
  pending: boolean
  removing: boolean
  kind: UsbKind
  identity: string
  label: string
  detail: string
  phys: string[]
}

export interface Vm {
  vmid: number
  node: string
  name: string
  status: string
  lock?: string | null
  /** How many usbN slots the VM can use: 14, or 5 for an old machine or OS type. */
  usbSlots: number
  usb: VmUsb[]
}

export interface HostDevice {
  key: string
  node: string
  bus: number
  devnum: number
  port?: string | null
  vendor: string
  product: string
  manufacturer?: string | null
  name?: string | null
  serial?: string | null
  speed?: string | null
  hub: boolean
  label: string
}

export interface MapEntry {
  node: string
  vendor?: string | null
  product?: string | null
  path?: string | null
}

export interface Mapping {
  id: string
  description?: string | null
  entries: MapEntry[]
  devices: string[]
}

export interface Node {
  name: string
  online: boolean
  /** False if the node's USB list could not be read: then nobody knows what is connected. */
  usbListed: boolean
}

export interface Inventory {
  cluster: string
  nodes: Node[]
  vms: Vm[]
  devices: HostDevice[]
  mappings: Mapping[]
  warnings: string[]
}

export interface VmRef {
  node: string
  vmid: number
}

export interface SlotRef extends VmRef {
  slot: string
}

export interface DeviceRef {
  spec: string
  node?: string | null
  source?: SlotRef | null
}

export interface Step {
  ok: boolean
  pending: boolean
  message: string
}

export interface Report {
  ok: boolean
  steps: Step[]
}

export type ErrorKind =
  | 'untrustedCert'
  | 'certChanged'
  | 'tfaRequired'
  | 'secretRequired'
  | 'auth'
  | 'api'
  | 'network'
  | 'invalid'
  | 'storage'
  | 'unknown'

export interface ApiError {
  kind: ErrorKind
  message: string
  fingerprint?: string
  expected?: string
  methods?: string[]
  status?: number
}

export function toError(e: unknown): ApiError {
  if (e && typeof e === 'object' && 'kind' in e && 'message' in e) return e as ApiError
  return { kind: 'unknown', message: e instanceof Error ? e.message : String(e) }
}

export const api = {
  loadConfig: () => invoke<Config>('load_config'),
  saveProfile: (profile: Profile, secret: string | null) => invoke<Config>('save_profile', { profile, secret }),
  deleteProfile: (id: string) => invoke<Config>('delete_profile', { id }),
  hasSecret: (id: string) => invoke<boolean>('has_secret', { id }),
  connect: (profileId: string, secret: string | null) => invoke<SessionInfo>('connect', { profileId, secret }),
  submitTfa: (code: string) => invoke<SessionInfo>('submit_tfa', { code }),
  trustCertificate: (profileId: string, fingerprint: string) =>
    invoke<Config>('trust_certificate', { profileId, fingerprint }),
  disconnect: () => invoke<void>('disconnect'),
  inventory: () => invoke<Inventory>('get_inventory'),
  moveDevice: (device: DeviceRef, target: VmRef | null) => invoke<Report>('move_device', { device, target }),
  detach: (slot: SlotRef) => invoke<Report>('detach', { slot }),
  applyGroup: (groupId: string, target: VmRef | null) => invoke<Report>('apply_group', { groupId, target }),
  saveGroup: (group: Group) => invoke<Config>('save_group', { group }),
  deleteGroup: (id: string) => invoke<Config>('delete_group', { id }),
  saveSettings: (settings: Settings) => invoke<Config>('save_settings', { settings })
}

/** The kind of a `usbN` value, as crates/pve-usb/src/spec.rs reads it. */
export function specKind(spec: string): UsbKind {
  const first = spec.split(',')[0].trim()
  if (first.startsWith('mapping=')) return 'mapping'
  const host = first.startsWith('host=') ? first.slice(5) : first.includes('=') ? '' : first
  if (host.toLowerCase() === 'spice') return 'spice'
  if (/^\d+-\d+(\.\d+)*$/.test(host)) return 'port'
  if (/^(0x)?[0-9a-f]{1,4}:(0x)?[0-9a-f]{1,4}$/i.test(host)) return 'host'
  return 'other'
}

export function newId(): string {
  return crypto.randomUUID()
}
