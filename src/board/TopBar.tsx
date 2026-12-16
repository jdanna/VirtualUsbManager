// The tab bar at the top of the node page and the group editor, and the
// draggable pills it holds.
import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from 'react'
import type { Group } from '../api'
import { useDrag, useDragSource, type DropTarget } from '../drag'
import { KIND_LABEL, type Row } from './rows'

/** Hold a dragged item over a tab this long to open it. */
const SPRING_MS = 450

// Keep in step with .pills in styles.css.
const PILL_MIN = 176
const PILL_GAP = 10
const PILLS_PAD = 24 // left + right padding

/** How many pill columns the bar has now, so a group can span them. */
const Cols = createContext(1)

interface TopBarProps<T extends string> {
  tabs: { id: T; label: string; count: number }[]
  tab: T
  onTab: (t: T) => void
  /** Text under the tabs. */
  hint?: ReactNode
  hintWarn?: boolean
  /** Makes the whole bar a drop target. */
  drop?: DropTarget
  dropText?: string
  children: ReactNode
}

export function TopBar<T extends string>({ tabs, tab, onTab, hint, hintWarn, drop, dropText, children }: TopBarProps<T>): JSX.Element {
  const { current } = useDrag()
  const spring = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(spring.current), [])
  const cls = drop?.over ? 'drop-ok' : drop?.active ? 'drop-target' : ''
  const pills = useRef<HTMLDivElement>(null)
  const [cols, setCols] = useState(1)
  useEffect(() => {
    const el = pills.current
    if (!el) return
    const measure = (): void => setCols(Math.max(1, Math.floor((el.clientWidth - PILLS_PAD + PILL_GAP) / (PILL_MIN + PILL_GAP))))
    measure()
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [])

  return (
    <div className={`topbar ${cls}`} {...drop?.props}>
      <div className="tabs" role="tablist">
        {tabs.map((t) => (
          <button
            key={t.id}
            role="tab"
            aria-selected={tab === t.id}
            className={tab === t.id ? 'tab active' : 'tab'}
            onClick={() => onTab(t.id)}
            onDragEnter={() => {
              if (!current() || t.id === tab) return
              window.clearTimeout(spring.current)
              spring.current = window.setTimeout(() => onTab(t.id), SPRING_MS)
            }}
            onDragLeave={() => window.clearTimeout(spring.current)}
            onDrop={() => window.clearTimeout(spring.current)}
          >
            {t.label}
            <span className="count">{t.count}</span>
          </button>
        ))}
      </div>
      {drop?.active && dropText ? (
        <div className="topbar-hint drop-text">{dropText}</div>
      ) : (
        hint && <div className={`topbar-hint ${hintWarn ? 'warn' : ''}`}>{hint}</div>
      )}
      <div className="pills" ref={pills}>
        <Cols.Provider value={cols}>{children}</Cols.Provider>
      </div>
    </div>
  )
}

/** The full details of a row, for its tooltip. */
function rowTip(row: Row, why?: string): string {
  const conflict = row.uses.length > 1
  return [
    row.fullTitle,
    ...row.meta,
    row.uses.length ? `On ${row.uses.map((u) => `${u.vm.name} (${u.vm.vmid}, ${u.entry.slot}${u.entry.pending ? ', applies on restart' : ''})`).join(', ')}` : row.unavailable ? '' : 'Not on a VM',
    conflict ? `Configured on ${row.uses.length} VMs. Moving it removes it from the others.` : '',
    row.hint ?? '',
    why ?? row.unavailable ?? ''
  ]
    .filter(Boolean)
    .join('\n')
}

/**
 * A draggable device: a fixed-size pill with a short name. The tooltip has
 * the full name and details. `blocked` says why it cannot be dragged, if it
 * cannot. A device that is not connected cannot be dragged unless `allowOffline`.
 */
export function DevicePill({ row, busy, blocked, allowOffline }: { row: Row; busy: boolean; blocked?: string; allowOffline?: boolean }): JSX.Element {
  const why = blocked ?? (allowOffline ? undefined : row.unavailable)
  const src = useDragSource(row.item, busy || why !== undefined)
  const conflict = row.uses.length > 1
  const status = row.unavailable
    ? { cls: 'off', text: 'Not connected' }
    : conflict
      ? { cls: 'conflict', text: `${row.uses.length} VMs` }
      : row.uses.length === 1
        ? { cls: row.uses[0].entry.pending ? 'pending' : 'vm', text: row.uses[0].vm.name }
        : { cls: 'free', text: 'Free' }
  return (
    <div className={`pill ${src.dragging ? 'dragging' : ''} ${why ? 'off' : ''}`} {...src.props} title={rowTip(row, why)}>
      <div className="pill-line">
        <span className={`kind-tag ${row.kind}`}>{KIND_LABEL[row.kind]}</span>
        {row.code && <span className="pill-code">{row.code}</span>}
        <span className={`pill-status ${status.cls}`}>{status.text}</span>
        {row.hint && <span className="pill-flag" aria-label="Shared ID" />}
      </div>
      <div className="pill-title">{row.title}</div>
      {row.place && <div className="pill-node">{row.place}</div>}
    </div>
  )
}

/** A draggable group, the same size as a device pill. */
export function GroupPill({ group, busy, where, partial }: { group: Group; busy: boolean; where?: string; partial?: boolean }): JSX.Element {
  const src = useDragSource({ type: 'group', id: group.id, name: group.name }, busy || group.items.length === 0)
  const tip = [group.name, ...group.items.map((i) => `· ${i.label}${i.node ? ` (${i.node})` : ''}`), where ? (partial ? `Moved to ${where}, but not all of its devices are there` : `All on ${where}`) : ''].filter(Boolean).join('\n')
  return (
    <div className={`pill group-pill ${src.dragging ? 'dragging' : ''} ${group.items.length === 0 ? 'off' : ''}`} {...src.props} title={tip}>
      <div className="pill-line">
        <span className="kind-tag group">GRP</span>
        <span className={`pill-status ${partial ? 'conflict' : where ? 'vm' : 'free'}`}>
          {group.items.length === 0 ? 'Empty' : where ? (partial ? `${where} · incomplete` : where) : `${group.items.length} ${group.items.length === 1 ? 'device' : 'devices'}`}
        </span>
      </div>
      <div className="pill-title">{group.name}</div>
    </div>
  )
}

/**
 * The devices of one group, side by side in a yellow outline. The outline and
 * its label drag the whole group (when `draggable`); each pill drags itself.
 */
export function GroupCluster(props: { group: Group; count: number; draggable: boolean; busy: boolean; children: ReactNode }): JSX.Element {
  const { group, count } = props
  const cols = useContext(Cols)
  const span = Math.max(1, Math.min(count, cols))
  const src = useDragSource({ type: 'group', id: group.id, name: group.name }, !props.draggable || props.busy)
  const tip = [`Group ${group.name}`, ...group.items.map((i) => `· ${i.label}${i.node ? ` (${i.node})` : ''}`), props.draggable ? 'Drag the label to move the whole group.' : ''].filter(Boolean).join('\n')
  return (
    <div
      className={`pill-cluster ${src.dragging ? 'dragging' : ''} ${props.draggable ? 'can-drag' : ''}`}
      style={{ gridColumn: `span ${span}`, gridRow: `span ${Math.ceil(count / span)}`, gridTemplateColumns: `repeat(${span}, minmax(0, 1fr))` }}
      {...src.props}
    >
      <span className="cluster-label" title={tip}>
        {group.name}
      </span>
      {props.children}
    </div>
  )
}
