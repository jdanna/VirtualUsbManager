// The group editor: source devices in tabs at the top, one drop target per
// group below.
import { useEffect, useMemo, useState } from 'react'
import { specKind, type Group, type Inventory } from '../api'
import type { Use } from '../board'
import { Empty } from '../components'
import { useDropTarget } from '../drag'
import type { Actions } from '../pages/Workspace'
import type { Hidden } from '../hidden'
import { useStoredState } from '../stored'
import { buildRows, clusterRows, DEVICE_TABS, KIND_LABEL, type DeviceTab } from './rows'
import { DevicePill, GroupCluster, TopBar } from './TopBar'

interface Props {
  inv: Inventory
  usage: Map<string, Use[]>
  groups: Group[]
  actions: Actions
  hidden: Hidden
  /** A new group to open in rename mode. */
  editId: string | null
  onEditDone: () => void
}

export function GroupEditor({ inv, usage, groups, actions, hidden, editId, onEditDone }: Props): JSX.Element {
  const [tab, setTab] = useStoredState<DeviceTab>('editorTab', 'host', ['host', 'mapping', 'port'])
  const all = useMemo(() => buildRows(inv, usage, null), [inv, usage])
  const rows = {
    host: all.host.filter((r) => !hidden.has(r.item)),
    mapping: all.mapping.filter((r) => !hidden.has(r.item)),
    port: all.port.filter((r) => !hidden.has(r.item))
  }

  return (
    <div className="split">
      <TopBar
        tabs={DEVICE_TABS.map((t) => ({ ...t, count: rows[t.id].length }))}
        tab={tab}
        onTab={setTab}
        hint="Drag a device onto a group below. A group can hold a device that is not connected now, but it moves only when every device is connected."
      >
        {rows[tab].length === 0 ? (
          <div className="pills-empty">{tab === 'mapping' ? 'No USB resource mappings.' : 'No USB devices found.'}</div>
        ) : (
          // Unconnected devices can still go in a group.
          clusterRows(rows[tab], groups).map((c) =>
            c.group === null ? (
              <DevicePill key={c.rows[0].key} row={c.rows[0]} busy={false} allowOffline />
            ) : (
              <GroupCluster key={`g:${c.group.id}`} group={c.group} count={c.rows.length} draggable={false} busy={false}>
                {c.rows.map((r) => (
                  <DevicePill key={r.key} row={r} busy={false} allowOffline />
                ))}
              </GroupCluster>
            )
          )
        )}
      </TopBar>

      <div className="split-rest">
        <div className="group-grid">
          {groups.length === 0 && <Empty>No groups yet. Click New group.</Empty>}
          {groups.map((g) => (
            <GroupBox key={g.id} group={g} actions={actions} editing={editId === g.id} onEditDone={onEditDone} />
          ))}
        </div>
      </div>
    </div>
  )
}

function GroupBox(props: { group: Group; actions: Actions; editing: boolean; onEditDone: () => void }): JSX.Element {
  const { group, actions } = props
  const [renaming, setRenaming] = useState(props.editing)
  const [name, setName] = useState(group.name)
  const drop = useDropTarget((item) => item.type === 'device' || item.type === 'entry', (item) => actions.dropOnGroup(item, group))

  useEffect(() => {
    if (props.editing) setRenaming(true)
  }, [props.editing])
  useEffect(() => setName(group.name), [group.name])

  const commit = (): void => {
    setRenaming(false)
    props.onEditDone()
    const trimmed = name.trim()
    if (trimmed && trimmed !== group.name) void actions.saveGroup({ ...group, name: trimmed })
    else setName(group.name)
  }

  return (
    <div className={`group-box ${drop.over ? 'drop-ok' : drop.active ? 'drop-target' : ''}`} {...drop.props}>
      <div className="group-box-head">
        <div className="grow">
          {renaming ? (
            <input
              className="input input-sm"
              aria-label="Group name"
              autoFocus
              value={name}
              onFocus={(e) => e.target.select()}
              onChange={(e) => setName(e.target.value)}
              onBlur={commit}
              onKeyDown={(e) => {
                if (e.key === 'Enter') commit()
                if (e.key === 'Escape') {
                  setName(group.name)
                  setRenaming(false)
                  props.onEditDone()
                }
              }}
            />
          ) : (
            <div className="group-name" title="Double-click to rename" onDoubleClick={() => setRenaming(true)}>
              {group.name}
            </div>
          )}
          <div className="group-count">
            {group.items.length} {group.items.length === 1 ? 'device' : 'devices'}
          </div>
        </div>
        <button className="btn btn-ghost btn-sm" onClick={() => setRenaming(true)}>
          Rename
        </button>
        <button className="btn btn-ghost btn-sm btn-danger" onClick={() => actions.deleteGroup(group)}>
          Delete
        </button>
      </div>
      <div className="group-items">
        {group.items.length === 0 && <div className="group-drop">{drop.active ? 'Drop to add' : 'Drop devices here'}</div>}
        {group.items.map((item, i) => (
          <div className="group-item" key={`${item.spec}@${item.node ?? ''}`} title={`${item.spec}${item.node ? ` on ${item.node}` : ''}`}>
            <span className={`kind-tag ${specKind(item.spec)}`}>{KIND_LABEL[specKind(item.spec)]}</span>
            <span className="grow">{item.label}</span>
            {item.node && <span className="badge badge-node">{item.node}</span>}
            <button
              className="icon-x"
              aria-label={`Remove ${item.label} from the group`}
              onClick={() => void actions.saveGroup({ ...group, items: group.items.filter((_, j) => j !== i) })}
            >
              ×
            </button>
          </div>
        ))}
        {group.items.length > 0 && drop.active && <div className="group-drop">Drop to add</div>}
      </div>
    </div>
  )
}
