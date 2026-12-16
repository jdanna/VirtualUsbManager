// VMs and devices the user hid by dragging them to Hidden in the sidebar.
// Kept per server in localStorage, like "Show stopped VMs".
import { useCallback, useState } from 'react'
import { specKind } from './api'
import type { DragItem } from './drag'

export interface HiddenItem {
  /** See `hideId`. */
  id: string
  kind: 'vm' | 'host' | 'port' | 'mapping' | 'other'
  label: string
  node: string | null
}

const key = (profileId: string): string => `hidden:${profileId}`

/**
 * A stable id for a VM or a device. A host device is its vendor and product
 * ID on its node, so it stays hidden when it moves to another port.
 */
export function hideId(item: DragItem): string | null {
  if (item.type === 'vm') return `vm:${item.node}/${item.vmid}`
  if (item.type !== 'device') return null
  const target = item.spec.split(',')[0].replace(/^(host|mapping)=/, '').toLowerCase()
  return `${specKind(item.spec)}:${item.node ?? ''}:${target}`
}

export function hiddenItem(item: DragItem): HiddenItem | null {
  const id = hideId(item)
  if (!id || (item.type !== 'vm' && item.type !== 'device')) return null
  const kind = item.type === 'vm' ? 'vm' : specKind(item.spec)
  return { id, kind: kind === 'spice' ? 'other' : kind, label: item.label, node: item.node }
}

function load(profileId: string): HiddenItem[] {
  try {
    const list = JSON.parse(localStorage.getItem(key(profileId)) ?? '[]')
    return Array.isArray(list) ? list.filter((x) => typeof x?.id === 'string') : []
  } catch {
    return []
  }
}

export function useHidden(profileId: string) {
  const [items, setItems] = useState<HiddenItem[]>(() => load(profileId))
  const save = useCallback(
    (next: HiddenItem[]) => {
      setItems(next)
      localStorage.setItem(key(profileId), JSON.stringify(next))
    },
    [profileId]
  )
  const ids = new Set(items.map((i) => i.id))
  return {
    items,
    has: (item: DragItem): boolean => {
      const id = hideId(item)
      return id !== null && ids.has(id)
    },
    hide: (item: DragItem): void => {
      const h = hiddenItem(item)
      if (h && !ids.has(h.id)) save([...items, h])
    },
    unhide: (id: string): void => save(items.filter((i) => i.id !== id)),
    clear: (): void => save([])
  }
}

export type Hidden = ReturnType<typeof useHidden>
