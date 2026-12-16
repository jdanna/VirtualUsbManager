import type { Vm, VmUsb } from '../api'
import { ROOT_ONLY, rootOnly, type GroupOnVm } from '../board'
import { useDrag, useDragSource, useDropTarget, type DragItem } from '../drag'
import type { Actions } from '../pages/Workspace'
import { shortName } from './rows'

interface Props {
  vm: Vm
  actions: Actions
  /** The groups this VM shows: complete ones, and assigned ones with devices missing. */
  groups: GroupOnVm[]
  /** Why an item cannot drop here: null if it can, 'same' if it is already here. */
  reason: (item: DragItem) => string | null
  /** Show the VM's node (on the all-nodes page). */
  showNode?: boolean
}

/** One VM tile: its groups and its USB entries as small pills. */
export function VmCard({ vm, actions, groups, reason, showNode }: Props): JSX.Element {
  const { drag } = useDrag()
  const drop = useDropTarget((item) => !actions.busy && reason(item) === null, (item) => actions.dropOnVm(item, vm))
  const why = drag ? reason(drag) : null
  const bad = why !== null && why !== 'same'
  const cls = drop.over ? 'drop-ok' : drop.active ? 'drop-target' : bad ? 'drop-bad dim' : ''
  const status = vm.status === 'running' ? 'running' : vm.status === 'paused' ? 'paused' : ''
  const used = vm.usb.filter((u) => !u.removing).length
  // The whole tile drags the VM (to Hidden). Its pills drag themselves.
  const handle = useDragSource({ type: 'vm', node: vm.node, vmid: vm.vmid, label: vm.name })
  // A complete group stands for its devices, so they are not shown one by one.
  const covered = new Set(groups.filter((g) => g.full).flatMap((g) => g.slots))
  const entries = vm.usb.filter((u) => !covered.has(u.slot))
  const tip = `Drag to Hidden in the sidebar to hide this VM.\n${vm.name} (${vm.vmid}) · ${vm.status}${vm.lock ? ` · locked (${vm.lock})` : ''}\n${used} of ${vm.usbSlots} USB slots used`

  return (
    <div className={`vm-card ${cls} ${handle.dragging ? 'dragging' : ''}`} {...drop.props} {...handle.props} title={bad ? why : undefined}>
      <div className="vm-head" title={tip}>
        <span className={`status-dot ${status}`} />
        <span className="vm-name">{vm.name}</span>
        {showNode && <span className="vm-node">{vm.node}</span>}
        <span className="vm-slots">
          {used}/{vm.usbSlots}
        </span>
        {vm.usb.length > 0 && (
          <button className="vm-save" title="Save this VM's USB devices as a group" onClick={() => actions.groupFromVm(vm)}>
            +grp
          </button>
        )}
      </div>
      {bad && <div className="vm-note">{why}</div>}
      <div className="vm-chips">
        {groups.map((g) => (
          <GroupChip key={g.group.id} state={g} actions={actions} />
        ))}
        {entries.map((u) => (
          <Chip key={u.slot} vm={vm} entry={u} actions={actions} />
        ))}
        {vm.usb.length === 0 && groups.length === 0 && <span className="vm-none">No USB</span>}
      </div>
    </div>
  )
}

function GroupChip({ state, actions }: { state: GroupOnVm; actions: Actions }): JSX.Element {
  const { group, full, missing } = state
  const locked = !actions.root && group.items.some((i) => rootOnly(i.spec))
  const src = useDragSource({ type: 'group', id: group.id, name: group.name }, actions.busy)
  const tip = [
    `Group ${group.name}`,
    ...group.items.map((i) => `${missing.includes(i) ? '✗' : '✓'} ${i.label}`),
    full ? '' : `${missing.length} of ${group.items.length} devices are not on this VM. Drag the group here again to move them.`
  ]
    .filter(Boolean)
    .join('\n')
  return (
    <div className={`chip group-chip ${full ? '' : 'partial'} ${src.dragging ? 'dragging' : ''}`} {...src.props} title={tip}>
      <span className="chip-kind group">G</span>
      <span className="chip-label">{group.name}</span>
      {!full && (
        <span className="chip-count">
          {group.items.length - missing.length}/{group.items.length}
        </span>
      )}
      <button
        className="chip-x"
        draggable={false}
        disabled={actions.busy || locked}
        aria-label={`Remove the group ${group.name} from this VM`}
        title={locked ? ROOT_ONLY : 'Remove every device of this group'}
        onClick={() => actions.applyGroup(group, null)}
      >
        ×
      </button>
    </div>
  )
}

const CHIP_KIND: Record<string, string> = { host: 'H', port: 'P', mapping: 'M', spice: 'S', other: 'U' }

function Chip({ vm, entry, actions }: { vm: Vm; entry: VmUsb; actions: Actions }): JSX.Element {
  const locked = !actions.root && rootOnly(entry.value)
  const src = useDragSource(
    { type: 'entry', spec: entry.value, node: vm.node, vmid: vm.vmid, slot: entry.slot, label: entry.label },
    actions.busy || entry.removing || locked
  )
  const tip = [
    entry.label,
    entry.detail,
    `${entry.slot}: ${entry.value}`,
    entry.removing ? 'Removed when the VM restarts' : entry.pending ? 'Applies when the VM restarts' : '',
    locked ? ROOT_ONLY : ''
  ]
    .filter(Boolean)
    .join('\n')
  return (
    <div className={`chip ${entry.removing ? 'removing' : ''} ${entry.pending ? 'pending' : ''} ${src.dragging ? 'dragging' : ''}`} {...src.props} title={tip}>
      <span className={`chip-kind ${entry.kind}`}>{CHIP_KIND[entry.kind]}</span>
      <span className="chip-label">{shortName(entry.label)}</span>
      {!entry.removing && (
        <button
          className="chip-x"
          draggable={false}
          disabled={actions.busy || locked}
          aria-label={`Remove ${entry.label} from ${vm.name}`}
          onClick={() => actions.detach(vm, entry.slot)}
        >
          ×
        </button>
      )}
    </div>
  )
}
