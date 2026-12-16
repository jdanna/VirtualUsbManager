// Builds the device pills for the Host, Mapping and Port tabs.
import type { Group, Inventory, UsbKind } from '../api'
import { isGroupItem, type Use } from '../board'
import type { DragItem } from '../drag'

export type DeviceTab = 'host' | 'mapping' | 'port'

export const DEVICE_TABS: { id: DeviceTab; label: string }[] = [
  { id: 'host', label: 'Host' },
  { id: 'mapping', label: 'Mapping' },
  { id: 'port', label: 'Port' }
]

export const KIND_LABEL: Record<UsbKind, string> = { host: 'HOST', port: 'PORT', mapping: 'MAP', spice: 'SPICE', other: 'USB' }

// Words that make USB names long and say little.
const NOISE = /\b(inc|corp|corporation|co|ltd|llc|gmbh|technology|technologies|electronics|semiconductor|international|computer|devices?)\b\.?,?/gi

/** A short device name for a pill. The full name goes in the tooltip. */
export function shortName(label: string): string {
  const short = label
    .replace(/\([^)]*\)/g, '')
    .replace(NOISE, '')
    .replace(/[,.]+(\s|$)/g, '$1')
    .replace(/\s+/g, ' ')
    .trim()
  return short || label
}

export interface Row {
  key: string
  item: Extract<DragItem, { type: 'device' }>
  kind: UsbKind
  /** A short name for the pill. */
  title: string
  /** The full name, for the tooltip. */
  fullTitle: string
  /** The node, when the pills come from more than one node. */
  place?: string
  /** A short code for the top row, such as a port path. */
  code?: string
  meta: string[]
  uses: Use[]
  /** A warning, such as twin devices that share one ID. */
  hint?: string
  /** Why the device cannot be passed through now, if it cannot. */
  unavailable?: string
}

/**
 * The rows for each tab. With `node`, only what a VM on that node can use;
 * without it, everything in the cluster (for the group editor).
 */
export function buildRows(inv: Inventory, usage: Map<string, Use[]>, node: string | null): Record<DeviceTab, Row[]> {
  const out: Record<DeviceTab, Row[]> = { host: [], mapping: [], port: [] }
  const multiNode = inv.nodes.length > 1
  const showNode = node === null && multiNode
  const listed = (n: string): boolean => inv.nodes.find((x) => x.name === n)?.usbListed ?? false
  const usesOf = (...keys: string[]): Use[] => {
    const list: Use[] = []
    for (const k of keys) for (const u of usage.get(k) ?? []) if (!list.some((o) => o.vm === u.vm)) list.push(u)
    return list
  }
  const devices = inv.devices.filter((d) => !d.hub && (node === null || d.node === node))

  for (const d of devices) {
    const twins = devices.filter((o) => o.node === d.node && o.vendor === d.vendor && o.product === d.product).length
    out.host.push({
      key: `h:${d.key}`,
      item: { type: 'device', spec: `host=${d.vendor}:${d.product}`, node: d.node, label: d.label },
      kind: 'host',
      title: shortName(d.label),
      fullTitle: d.label,
      place: showNode ? d.node : undefined,
      meta: [`${d.vendor}:${d.product}`, ...(showNode ? [d.node] : [])],
      uses: usesOf(d.key, `host:${d.node}:${d.vendor}:${d.product}`),
      hint: twins > 1 ? `${twins} devices share this ID. A VM gets all of them: use the Port tab to pick one.` : undefined
    })
    if (d.port) {
      out.port.push({
        key: `p:${d.key}`,
        item: { type: 'device', spec: `host=${d.port}`, node: d.node, label: `Port ${d.port}` },
        kind: 'port',
        title: shortName(d.label),
        code: d.port,
        fullTitle: `Port ${d.port}`,
        place: showNode ? d.node : undefined,
        meta: [d.label, ...(showNode ? [d.node] : [])],
        uses: usesOf(d.key, `port:${d.node}:${d.port}`)
      })
    }
  }

  // Ports that a VM uses but that have nothing plugged in now.
  for (const vm of inv.vms) {
    if (node !== null && vm.node !== node) continue
    for (const u of vm.usb) {
      if (u.kind !== 'port' || u.phys.length > 0 || out.port.some((r) => r.key === `p:${u.identity}`)) continue
      out.port.push({
        key: `p:${u.identity}`,
        item: { type: 'device', spec: `host=${u.label.replace(/^Port /, '')}`, node: vm.node, label: u.label },
        kind: 'port',
        title: 'Nothing connected',
        code: u.label.replace(/^Port /, ''),
        fullTitle: u.label,
        place: showNode ? vm.node : undefined,
        meta: ['Nothing connected', ...(showNode ? [vm.node] : [])],
        uses: usesOf(u.identity),
        unavailable: listed(vm.node) ? `Nothing is connected to this port on ${vm.node}.` : undefined
      })
    }
  }

  for (const m of inv.mappings) {
    const nodes = [...new Set(m.entries.map((e) => e.node))]
    if (node !== null && !nodes.includes(node)) continue
    const present = [...new Set(m.devices.map((k) => k.split('/')[0]))]
    const here = node === null ? present.length > 0 : present.includes(node)
    const known = node === null ? nodes.some(listed) : listed(node)
    out.mapping.push({
      key: `m:${m.id}`,
      item: { type: 'device', spec: `mapping=${m.id}`, node: null, label: m.id },
      kind: 'mapping',
      title: m.id,
      fullTitle: m.id,
      meta: [
        ...(m.description ? [m.description] : []),
        ...(node === null && multiNode ? [`${nodes.length === 1 ? 'Node' : 'Nodes'} ${nodes.join(', ')}`] : [])
      ],
      uses: usesOf(`mapping:${m.id}`),
      unavailable: known && !here ? `No device of this mapping is connected${node ? ` to ${node}` : ''}.` : undefined,
      place: node === null && multiNode ? nodes.join(', ') : undefined
    })
  }
  // By node, then by port path or name.
  const byNode = (a: Row, b: Row): number =>
    (a.item.node ?? a.place ?? '').localeCompare(b.item.node ?? b.place ?? '') || (a.code ?? a.title).localeCompare(b.code ?? b.title, undefined, { numeric: true })
  for (const list of Object.values(out)) list.sort(byNode)
  return out
}

/** Pills of one tab, with the devices of each group next to each other. */
export type Cluster = { group: Group; rows: Row[] } | { group: null; rows: [Row] }

/**
 * Puts the rows that belong to a group together, in group order, then the
 * rest. A device in two groups goes with the first one.
 */
export function clusterRows(rows: Row[], groups: Group[]): Cluster[] {
  const used = new Set<string>()
  const out: Cluster[] = []
  for (const group of groups) {
    const members = rows.filter((r) => !used.has(r.key) && group.items.some((i) => isGroupItem(i, r.item)))
    if (members.length === 0) continue
    for (const r of members) used.add(r.key)
    out.push({ group, rows: members })
  }
  for (const r of rows) if (!used.has(r.key)) out.push({ group: null, rows: [r] })
  return out
}
