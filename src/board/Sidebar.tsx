// The sidebar: saved hosts, the nodes of the connected one, and the group
// editor below a separator.
import type { Node, Profile, SessionInfo } from '../api'
import { useDropTarget, type DragItem } from '../drag'

/** `cluster` shows every node of the connected host on one page. */
export type View = { kind: 'servers' } | { kind: 'cluster' } | { kind: 'node'; node: string } | { kind: 'groups' } | { kind: 'hidden' }

interface Props {
  profiles: Profile[]
  session: SessionInfo | null
  /** The connected cluster's nodes, once read. */
  nodes: Node[] | null
  /** Running VMs per node. */
  running?: Map<string, number>
  groupCount: number
  view: View
  onView: (v: View) => void
  onConnect: (p: Profile) => void
  onDisconnect: () => void
  hiddenCount?: number
  /** Hides a VM or device dropped on Hidden. */
  onHide?: (item: DragItem) => void
}

export function Sidebar({ profiles, session, nodes, running, groupCount, view, onView, onConnect, onDisconnect, hiddenCount = 0, onHide }: Props): JSX.Element {
  const hide = useDropTarget((item) => !!onHide && (item.type === 'vm' || item.type === 'device'), (item) => onHide?.(item))
  return (
    <>
      <div className="side-section">
        <div className="side-title">
          <span>Hosts</span>
          <button className="link" onClick={() => onView({ kind: 'servers' })}>
            {profiles.length ? 'Manage' : 'Add'}
          </button>
        </div>
        <ul>
          {profiles.map((p) => {
            const connected = session?.profileId === p.id
            return (
              <li key={p.id}>
                <button
                  className={`host-pill ${connected ? 'connected' : ''} ${connected && view.kind === 'cluster' ? 'active' : ''}`}
                  title={connected ? `All nodes on one page\n${session.user} on ${session.server}` : `Connect to ${p.url}`}
                  onClick={() => (connected ? onView({ kind: 'cluster' }) : onConnect(p))}
                >
                  <span className={`status-dot ${connected ? 'running' : ''}`} />
                  <span className="grow">{p.name}</span>
                </button>
                {connected && (
                  <ul className="node-pills">
                    {(nodes ?? []).map((n) => (
                      <li key={n.name}>
                        <button
                          className={`nav-item node-pill ${view.kind === 'node' && view.node === n.name ? 'active' : ''}`}
                          disabled={!n.online}
                          title={n.online ? undefined : 'This node is offline.'}
                          onClick={() => onView({ kind: 'node', node: n.name })}
                        >
                          <span className="grow">{n.name}</span>
                          <span className="count">{n.online ? (running?.get(n.name) ?? 0) : 'offline'}</span>
                        </button>
                      </li>
                    ))}
                    {nodes === null && <li className="node-pill-wait">Reading the cluster...</li>}
                    <li>
                      <button className="link node-disconnect" onClick={onDisconnect}>
                        Disconnect
                      </button>
                    </li>
                  </ul>
                )}
              </li>
            )
          })}
        </ul>
      </div>

      <hr className="side-sep" />

      <div className="side-section">
        <button
          className={`nav-item ${view.kind === 'groups' ? 'active' : ''}`}
          disabled={!session}
          title={session ? 'Edit device groups' : 'Connect to a host to edit its groups.'}
          onClick={() => onView({ kind: 'groups' })}
        >
          <span className="grow">Groups</span>
          {session && <span className="count">{groupCount}</span>}
        </button>
      </div>

      <hr className="side-sep" />

      <div className="side-section">
        <button
          className={`nav-item hidden-target ${view.kind === 'hidden' ? 'active' : ''} ${hide.over ? 'drop-ok' : hide.active ? 'drop-target' : ''}`}
          disabled={!session}
          title={session ? 'Drag a VM or a device here to hide it. Click to see and unhide them.' : 'Connect to a host first.'}
          onClick={() => onView({ kind: 'hidden' })}
          {...hide.props}
        >
          <span className="grow">{hide.active ? 'Drop to hide' : 'Hidden'}</span>
          {session && <span className="count">{hiddenCount}</span>}
        </button>
      </div>
    </>
  )
}
