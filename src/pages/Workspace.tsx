import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { api, newId, toError, type ApiError, type Config, type Group, type Inventory, type Profile, type Report, type SessionInfo, type Vm } from '../api'
import { dropReason, groupOnVm, groupOnVmState, type Use, itemNode, ROOT_ONLY, ROOT_ONLY_SHORT, rootOnly, sameDeviceIn, usageIndex } from '../board'
import { GroupEditor } from '../board/GroupEditor'
import { buildRows, clusterRows, DEVICE_TABS, type DeviceTab } from '../board/rows'
import { Sidebar, type View } from '../board/Sidebar'
import { DevicePill, GroupCluster, GroupPill, TopBar } from '../board/TopBar'
import { VmCard } from '../board/VmCard'
import { Empty, Notice, PageHeader, Shell } from '../components'
import { useDrag, useDropTarget, type DragItem } from '../drag'
import { ConnectPage } from './ConnectPage'
import { HiddenPage } from './HiddenPage'
import { useHidden, type Hidden } from '../hidden'
import { useStoredState } from '../stored'
import { useAssignments, type Assignments } from '../assigned'

interface Props {
  config: Config
  setConfig: (c: Config) => void
  session: SessionInfo
  onConnected: (s: SessionInfo) => void
  onDisconnect: () => void
  view: View
  setView: (v: View) => void
  /** A profile to connect to from the sidebar. */
  request: string | null
  onRequest: (p: Profile) => void
  onRequestDone: () => void
  foot: ReactNode
}

const REFRESH_CHOICES = [0, 10, 15, 30, 60]
const SHOW_STOPPED_KEY = 'showStoppedVms'

export interface Actions {
  busy: boolean
  /** A root@pam password session: the only one that may change host and port entries. */
  root: boolean
  dropOnVm: (item: DragItem, vm: Vm) => void
  /** A VM entry (or a group on a VM) dropped on a remove target: take it off. */
  remove: (item: DragItem) => void
  dropOnGroup: (item: DragItem, group: Group) => void
  detach: (vm: Vm, slot: string) => void
  applyGroup: (group: Group, vm: Vm | null) => void
  saveGroup: (group: Group) => Promise<void>
  deleteGroup: (group: Group) => void
  groupFromVm: (vm: Vm) => void
}

export function Workspace(props: Props): JSX.Element {
  const { config, setConfig, session, onDisconnect, view, setView, foot } = props
  const [inv, setInv] = useState<Inventory | null>(null)
  const [loadError, setLoadError] = useState<ApiError | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [report, setReport] = useState<Report | null>(null)
  const [updated, setUpdated] = useState<Date | null>(null)
  const [editGroup, setEditGroup] = useState<string | null>(null)
  const [showStopped, setShowStopped] = useState(() => localStorage.getItem(SHOW_STOPPED_KEY) === '1')
  const hidden = useHidden(session.profileId)
  const assigned = useAssignments(session.profileId)
  const { drag } = useDrag()
  const loading = useRef(false)

  const groups = config.groups.filter((g) => g.profileId === session.profileId)
  const refreshSecs = config.settings.refreshSecs
  // An API token of root@pam is 'root@pam!name', which Proxmox does not treat as root.
  const root = session.user === 'root@pam'

  const refresh = useCallback(async (): Promise<void> => {
    if (loading.current) return
    loading.current = true
    try {
      setInv(await api.inventory())
      setLoadError(null)
      setUpdated(new Date())
    } catch (e) {
      setLoadError(toError(e))
    } finally {
      loading.current = false
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  // Auto refresh, but not during a drag or a change, and not while hidden.
  useEffect(() => {
    if (!refreshSecs || busy || drag) return
    const t = window.setInterval(() => {
      if (document.visibilityState === 'visible') void refresh()
    }, refreshSecs * 1000)
    return () => window.clearInterval(t)
  }, [refreshSecs, busy, drag, refresh])

  // A result with no failure and no pending restart closes by itself.
  useEffect(() => {
    if (!report || !report.ok || report.steps.some((s) => s.pending)) return
    const t = window.setTimeout(() => setReport(null), 6000)
    return () => window.clearTimeout(t)
  }, [report])

  /** Runs one change. `after` sees the result before the refresh. */
  const run = async (label: string, call: () => Promise<Report>, after?: (r: Report) => void): Promise<void> => {
    setBusy(label)
    setReport(null)
    try {
      const r = await call()
      after?.(r)
      setReport(r)
    } catch (e) {
      setReport({ ok: false, steps: [{ ok: false, pending: false, message: toError(e).message }] })
    } finally {
      setBusy(null)
      await refresh()
    }
  }

  const saveGroup = async (group: Group): Promise<void> => {
    try {
      setConfig(await api.saveGroup(group))
    } catch (e) {
      setReport({ ok: false, steps: [{ ok: false, pending: false, message: toError(e).message }] })
    }
  }

  const ref = (vm: Vm) => ({ node: vm.node, vmid: vm.vmid })

  const actions: Actions = {
    busy: busy !== null,
    root,
    dropOnVm: (item, vm) => {
      if (item.type === 'group') {
        // The group is all or nothing: it is assigned only if the move went ahead.
        void run(`Moving ${item.name} to ${vm.name}`, () => api.applyGroup(item.id, ref(vm)), (r) => r.steps.some((s) => s.ok) && assigned.set(item.id, vm))
      } else if (item.type !== 'vm') {
        const source = item.type === 'entry' ? { node: item.node, vmid: item.vmid, slot: item.slot } : null
        void run(`Moving ${item.label} to ${vm.name}`, () => api.moveDevice({ spec: item.spec, node: item.node, source }, ref(vm)))
      }
    },
    remove: (item) => {
      if (item.type === 'entry') {
        void run(`Removing ${item.label}`, () => api.detach({ node: item.node, vmid: item.vmid, slot: item.slot }))
      } else if (item.type === 'group') {
        void run(`Releasing ${item.name}`, () => api.applyGroup(item.id, null), (r) => r.ok && assigned.set(item.id, null))
      }
    },
    dropOnGroup: (item, group) => {
      if (item.type === 'group' || item.type === 'vm' || !inv) return
      const node = item.node ? itemNode(item.spec, item.node) : null
      // One device once per group: a VM cannot use the same hardware twice.
      const twin = sameDeviceIn(group, { spec: item.spec, node }, inv)
      if (twin) {
        const msg =
          twin.spec === item.spec ? `${group.name} already has ${item.label}.` : `${item.label} is the same device as ${twin.label}, which ${group.name} already has.`
        setReport({ ok: false, steps: [{ ok: false, pending: false, message: msg }] })
        return
      }
      void saveGroup({ ...group, items: [...group.items, { spec: item.spec, node, label: item.label }] })
    },
    detach: (vm, slot) => {
      const entry = vm.usb.find((u) => u.slot === slot)
      void run(`Removing ${entry?.label ?? slot}`, () => api.detach({ node: vm.node, vmid: vm.vmid, slot }))
    },
    applyGroup: (group, vm) => {
      if (vm) void run(`Moving ${group.name} to ${vm.name}`, () => api.applyGroup(group.id, ref(vm)), (r) => r.steps.some((s) => s.ok) && assigned.set(group.id, vm))
      else void run(`Releasing ${group.name}`, () => api.applyGroup(group.id, null), (r) => r.ok && assigned.set(group.id, null))
    },
    saveGroup,
    deleteGroup: (group) => {
      if (!window.confirm(`Delete the group "${group.name}"? The devices stay where they are.`)) return
      api.deleteGroup(group.id).then(setConfig, (e) => setReport({ ok: false, steps: [{ ok: false, pending: false, message: toError(e).message }] }))
    },
    groupFromVm: (vm) => {
      const items = vm.usb
        .filter((u) => u.kind !== 'spice' && u.kind !== 'other' && !u.removing)
        .map((u) => ({ spec: u.value, node: itemNode(u.value, vm.node), label: u.label }))
      const group: Group = { id: newId(), profileId: session.profileId, name: `${vm.name} devices`, items }
      void saveGroup(group).then(() => {
        assigned.set(group.id, vm)
        setEditGroup(group.id)
        setView({ kind: 'groups' })
      })
    }
  }

  const newGroup = (): void => {
    const group: Group = { id: newId(), profileId: session.profileId, name: 'New group', items: [] }
    void saveGroup(group).then(() => setEditGroup(group.id))
  }

  const usage = useMemo(() => (inv ? usageIndex(inv) : new Map()), [inv])
  const running = useMemo(() => {
    const m = new Map<string, number>()
    for (const v of inv?.vms ?? []) if (v.status === 'running') m.set(v.node, (m.get(v.node) ?? 0) + 1)
    return m
  }, [inv])

  // Open the first online node when the view names none, or a node that is gone.
  useEffect(() => {
    if (!inv || view.kind !== 'node') return
    if (!inv.nodes.some((n) => n.name === view.node && n.online)) {
      const first = inv.nodes.find((n) => n.online) ?? inv.nodes[0]
      if (first && first.name !== view.node) setView({ kind: 'node', node: first.name })
    }
  }, [inv, view, setView])

  const side = (
    <Sidebar
      profiles={config.profiles}
      session={session}
      nodes={inv?.nodes ?? null}
      running={running}
      groupCount={groups.length}
      view={view}
      onView={setView}
      onConnect={props.onRequest}
      onDisconnect={onDisconnect}
      hiddenCount={hidden.items.length}
      onHide={hidden.hide}
    />
  )

  if (view.kind === 'servers') {
    return (
      <Shell side={side} foot={foot}>
        <ConnectPage
          config={config}
          setConfig={setConfig}
          onConnected={props.onConnected}
          connectedId={session.profileId}
          request={props.request}
          onRequestDone={props.onRequestDone}
        />
      </Shell>
    )
  }

  const authLost = loadError?.kind === 'auth'
  const toolbar = (
    <div className="toolbar">
      {updated && <span className="muted">Updated {updated.toLocaleTimeString()}</span>}
      {(view.kind === 'node' || view.kind === 'cluster') && (
        <label className="check muted">
          <input
            type="checkbox"
            checked={showStopped}
            onChange={(e) => {
              setShowStopped(e.target.checked)
              localStorage.setItem(SHOW_STOPPED_KEY, e.target.checked ? '1' : '0')
            }}
          />
          Show stopped VMs
        </label>
      )}
      <select
        className="select select-sm"
        aria-label="Auto refresh"
        value={refreshSecs}
        onChange={(e) => api.saveSettings({ ...config.settings, refreshSecs: Number(e.target.value) }).then(setConfig, () => undefined)}
      >
        {REFRESH_CHOICES.map((s) => (
          <option key={s} value={s}>
            {s ? `Refresh every ${s} s` : 'Auto refresh off'}
          </option>
        ))}
      </select>
      <button className="btn" disabled={busy !== null} onClick={() => void refresh()}>
        Refresh
      </button>
    </div>
  )

  // The datacenter view (cluster) shows every node: nodeName is null there.
  const nodeName = view.kind === 'node' ? view.node : null
  const nodeVms = (inv?.vms ?? [])
    .filter((v) => nodeName === null || v.node === nodeName)
    .sort((a, b) => a.node.localeCompare(b.node) || a.vmid - b.vmid)
  const visibleVms = nodeVms.filter((v) => !hidden.has({ type: 'vm', node: v.node, vmid: v.vmid, label: v.name }))
  const shownVms = visibleVms.filter((v) => showStopped || v.status === 'running')
  const stopped = visibleVms.length - shownVms.length

  return (
    <Shell side={side} foot={foot}>
      {view.kind === 'hidden' ? (
        <PageHeader title="Hidden" subtitle="VMs and devices you dragged to Hidden. They stay as they are on the server.">
          {hidden.items.length > 0 && (
            <button className="btn" onClick={hidden.clear}>
              Unhide all
            </button>
          )}
        </PageHeader>
      ) : view.kind === 'groups' ? (
        <PageHeader title="Groups" subtitle="A group moves a set of devices in one drag.">
          {toolbar}
          <button className="btn btn-primary" onClick={newGroup}>
            New group
          </button>
        </PageHeader>
      ) : (
        <PageHeader
          title={nodeName ?? inv?.cluster ?? 'Proxmox VE'}
          subtitle={
            !inv
              ? 'Reading the cluster...'
              : nodeName === null
                ? `All nodes · ${inv.nodes.length} ${inv.nodes.length === 1 ? 'node' : 'nodes'} · ${inv.vms.filter((v) => v.status === 'running').length} running VMs · ${inv.devices.filter((d) => !d.hub).length} USB devices`
                : `${inv.cluster} · ${running.get(nodeName) ?? 0} running VMs · ${inv.devices.filter((d) => d.node === nodeName && !d.hub).length} USB devices`
          }
        >
          {toolbar}
        </PageHeader>
      )}

      {loadError && (
        <Notice kind="error">
          <div className="report-head">
            <span>{loadError.message}</span>
            {authLost && (
              <button className="btn btn-sm" onClick={onDisconnect}>
                Connect again
              </button>
            )}
          </div>
        </Notice>
      )}

      <StatusPill busy={busy} report={report} onClose={() => setReport(null)} />

      {inv && inv.warnings.length > 0 && (
        <Notice>
          {inv.warnings.map((w) => (
            <div key={w}>{w}</div>
          ))}
        </Notice>
      )}

      {!inv ? (
        loadError ? null : <Empty>Reading the cluster...</Empty>
      ) : view.kind === 'hidden' ? (
        <HiddenPage hidden={hidden} />
      ) : view.kind === 'groups' ? (
        <GroupEditor inv={inv} usage={usage} groups={groups} actions={actions} hidden={hidden} editId={editGroup} onEditDone={() => setEditGroup(null)} />
      ) : (
        <NodeBoard
          inv={inv}
          node={nodeName}
          vms={shownVms}
          stopped={stopped}
          hidden={hidden}
          assigned={assigned}
          usage={usage}
          groups={groups}
          actions={actions}
        />
      )}
    </Shell>
  )
}

type BarTab = DeviceTab | 'groups'

/** The node page: devices and groups at the top, the node's VMs side by side below. */
function NodeBoard(props: {
  inv: Inventory
  /** The node shown, or null for every node. */
  node: string | null
  vms: Vm[]
  /** Stopped VMs not shown. */
  stopped: number
  hidden: Hidden
  assigned: Assignments
  usage: Map<string, Use[]>
  groups: Group[]
  actions: Actions
}): JSX.Element {
  const { inv, node, vms, usage, groups, actions, hidden, assigned } = props
  const [tab, setTab] = useStoredState<BarTab>('nodeTab', 'host', ['host', 'mapping', 'port', 'groups'])
  const all = useMemo(() => buildRows(inv, usage, node), [inv, usage, node])
  const rows = {
    host: all.host.filter((r) => !hidden.has(r.item)),
    mapping: all.mapping.filter((r) => !hidden.has(r.item)),
    port: all.port.filter((r) => !hidden.has(r.item))
  }
  // A VM entry, or a group on a VM, dropped here or below the VMs comes off its VM.
  const removable = (item: DragItem): boolean => {
    if (actions.busy) return false
    if (item.type === 'entry') return actions.root || !rootOnly(item.spec)
    if (item.type === 'group') {
      const g = groups.find((x) => x.id === item.id)
      return !!g && inv.vms.some((v) => groupOnVmState(g, v, assigned.on(g.id, v)) !== null) && (actions.root || !g.items.some((i) => rootOnly(i.spec)))
    }
    return false
  }
  const drop = useDropTarget((item) => item.type === 'entry' && removable(item), actions.remove)
  const below = useDropTarget(removable, actions.remove)
  const deviceTab = tab === 'groups' ? null : tab
  const lockedTab = !actions.root && (tab === 'host' || tab === 'port')

  return (
    <div className="split">
      <TopBar<BarTab>
        tabs={[...DEVICE_TABS.map((t) => ({ ...t, count: rows[t.id].length })), { id: 'groups', label: 'Groups', count: groups.length }]}
        tab={tab}
        onTab={setTab}
        hint={lockedTab ? ROOT_ONLY : tab === 'groups' ? 'Drag a group onto a VM to move all of its devices. Edit groups in the sidebar.' : 'Drag a device onto a VM. Drag a VM entry up here to remove it.'}
        hintWarn={lockedTab}
        drop={drop}
        dropText="Drop here to remove it from its VM"
      >
        {deviceTab === null ? (
          groups.length === 0 ? (
            <div className="pills-empty">No groups yet. Make them in Groups, or use Save group on a VM.</div>
          ) : (
            groups.map((g) => {
              const full = inv.vms.find((v) => groupOnVm(g, v, inv))
              const part = full ? null : inv.vms.find((v) => assigned.on(g.id, v))
              return <GroupPill key={g.id} group={g} busy={actions.busy} where={full?.name ?? part?.name} partial={!!part} />
            })
          )
        ) : rows[deviceTab].length === 0 ? (
          <div className="pills-empty">{deviceTab === 'mapping' ? `No USB resource mappings${node ? ` for ${node}` : ''}.` : `No USB devices${node ? ` on ${node}` : ''}.`}</div>
        ) : (
          clusterRows(rows[deviceTab], groups).map((c) =>
            c.group === null ? (
              <DevicePill key={c.rows[0].key} row={c.rows[0]} busy={actions.busy} blocked={lockedTab ? ROOT_ONLY_SHORT : undefined} />
            ) : (
              <GroupCluster key={`g:${c.group.id}`} group={c.group} count={c.rows.length} draggable busy={actions.busy}>
                {c.rows.map((r) => (
                  <DevicePill key={r.key} row={r} busy={actions.busy} blocked={lockedTab ? ROOT_ONLY_SHORT : undefined} />
                ))}
              </GroupCluster>
            )
          )
        )}
      </TopBar>

      <div className="split-rest">
        {vms.length === 0 ? (
          <Empty>
            {props.stopped > 0
              ? `No running VMs${node ? ` on ${node}` : ''}. ${props.stopped} stopped ${props.stopped === 1 ? 'VM is' : 'VMs are'} not shown.`
              : `No VMs to show${node ? ` on ${node}` : ''}. Containers (LXC) and hidden VMs are not shown.`}
          </Empty>
        ) : (
          <div className="vm-columns">
            {vms.map((vm) => (
              <VmCard
                key={`${vm.node}/${vm.vmid}`}
                showNode={node === null && inv.nodes.length > 1}
                vm={vm}
                actions={actions}
                groups={groups.map((g) => groupOnVmState(g, vm, assigned.on(g.id, vm))).filter((s) => s !== null)}
                reason={(item) => dropReason(item, vm, inv, groups, actions.root)}
              />
            ))}
          </div>
        )}

        <div className={`remove-zone ${below.over ? 'drop-ok' : below.active ? 'drop-target' : ''}`} {...below.props}>
          {below.active ? 'Drop here to remove it from its VM' : 'Drag a USB device or group here to remove it from its VM'}
        </div>
      </div>
    </div>
  )
}

/**
 * The status of a change, floating at the bottom of the window so the page
 * does not move: what runs now, then the result.
 */
function StatusPill({ busy, report, onClose }: { busy: string | null; report: Report | null; onClose: () => void }): JSX.Element | null {
  const { drag } = useDrag()
  if (!busy && !report) return null
  // It must not cover a drop target during a drag.
  const cls = `status-pill ${drag ? 'ghost' : ''}`
  if (busy) {
    return (
      <div className={`${cls} status-busy`} role="status">
        <span className="status-spin" aria-hidden />
        <span>{busy}...</span>
      </div>
    )
  }
  const r = report!
  const pending = r.steps.some((s) => s.pending)
  const kind = !r.ok ? 'error' : pending ? 'warn' : 'info'
  const changed = r.steps.some((s) => s.ok)
  const title = !r.ok ? (changed ? 'Some changes failed' : 'Nothing changed') : pending ? 'Done. Some changes wait for a VM restart.' : 'Done'
  return (
    <div className={`${cls} status-${kind}`} role="status">
      <div className="report-head">
        <span>{title}</span>
        <button className="btn btn-ghost btn-sm" onClick={onClose}>
          Dismiss
        </button>
      </div>
      <ul className="report-steps">
        {r.steps.map((s, i) => (
          <li key={i}>{s.ok ? s.message : <strong>{s.message}</strong>}</li>
        ))}
      </ul>
    </div>
  )
}
