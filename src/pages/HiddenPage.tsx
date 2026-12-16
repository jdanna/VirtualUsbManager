// The list of hidden VMs and devices, with a way to unhide each.
import { Empty } from '../components'
import type { Hidden, HiddenItem } from '../hidden'

const KIND: Record<HiddenItem['kind'], string> = { vm: 'VM', host: 'HOST', port: 'PORT', mapping: 'MAP', other: 'USB' }

export function HiddenPage({ hidden }: { hidden: Hidden }): JSX.Element {
  if (hidden.items.length === 0) {
    return <Empty>Nothing is hidden. Drag a VM (by its name) or a device pill to Hidden in the sidebar to hide it.</Empty>
  }
  const vms = hidden.items.filter((i) => i.kind === 'vm')
  const devices = hidden.items.filter((i) => i.kind !== 'vm')
  return (
    <>
      {[
        { title: 'VMs', list: vms },
        { title: 'USB devices', list: devices }
      ]
        .filter((s) => s.list.length > 0)
        .map((s) => (
          <section key={s.title} className="hidden-section">
            <div className="section-title">{s.title}</div>
            <div className="list">
              {s.list.map((i) => (
                <div className="row hidden-row" key={i.id}>
                  <span className={`kind-tag ${i.kind}`}>{KIND[i.kind]}</span>
                  <div className="row-body">
                    <div className="row-title">{i.label}</div>
                    {i.node && <div className="row-desc">Node {i.node}</div>}
                  </div>
                  <div className="row-actions">
                    <button className="btn btn-sm" onClick={() => hidden.unhide(i.id)}>
                      Unhide
                    </button>
                  </div>
                </div>
              ))}
            </div>
          </section>
        ))}
    </>
  )
}
