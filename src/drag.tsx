// Drag and drop with the HTML5 API. The dragged item lives in React state, not
// in dataTransfer, because a drop target must know what is dragged during
// dragover (to show where it can go), and dataTransfer is unreadable then.
//
// tauri.conf.json sets dragDropEnabled: false on the window. Without it, Tauri
// takes over drag events for file drops and HTML5 drag and drop does not work
// on Windows.
import { createContext, useContext, useEffect, useRef, useState, type DragEvent, type ReactNode } from 'react'

export type DragItem =
  | { type: 'device'; spec: string; node: string | null; label: string }
  | { type: 'entry'; spec: string; node: string; vmid: number; slot: string; label: string }
  | { type: 'group'; id: string; name: string }
  | { type: 'vm'; node: string; vmid: number; label: string }

interface DragState {
  /** The dragged item, for rendering. It is set one tick after dragstart. */
  drag: DragItem | null
  /** The dragged item now. Event handlers read this, not `drag`. */
  current: () => DragItem | null
  start: (item: DragItem) => void
  end: () => void
}

const DragContext = createContext<DragState>({ drag: null, current: () => null, start: () => undefined, end: () => undefined })

export function DragProvider({ children }: { children: ReactNode }): JSX.Element {
  const [drag, setDrag] = useState<DragItem | null>(null)
  // dragenter and dragover can arrive before React renders the new state, so
  // drop targets check the item in this ref, which dragstart sets at once.
  const ref = useRef<DragItem | null>(null)
  const value: DragState = {
    drag,
    current: () => ref.current,
    start: (item) => {
      ref.current = item
      // Changing the DOM inside dragstart can cancel the drag in WebKit.
      setTimeout(() => {
        if (ref.current === item) setDrag(item)
      }, 0)
    },
    end: () => {
      ref.current = null
      setDrag(null)
    }
  }
  return <DragContext.Provider value={value}>{children}</DragContext.Provider>
}

export function useDrag(): DragState {
  return useContext(DragContext)
}

function labelOf(item: DragItem): string {
  return item.type === 'group' ? item.name : item.label
}

/** Props that make an element a drag source. */
export function useDragSource(item: DragItem, disabled = false) {
  const { drag, start, end } = useDrag()
  const dragging = drag !== null && JSON.stringify(drag) === JSON.stringify(item)
  return {
    dragging,
    props: {
      draggable: !disabled,
      onDragStart: (e: DragEvent) => {
        e.stopPropagation()
        // WebKit starts a drag only when there is data.
        e.dataTransfer.setData('text/plain', labelOf(item))
        e.dataTransfer.effectAllowed = 'move'
        start(item)
      },
      onDragEnd: end
    }
  }
}

/**
 * Props that make an element a drop target. `accept` decides if the current
 * item can drop here. `over` is true while an accepted item is above it.
 */
export function useDropTarget(accept: (item: DragItem) => boolean, onDrop: (item: DragItem) => void) {
  const { drag, current, end } = useDrag()
  const depth = useRef(0)
  const [over, setOver] = useState(false)
  const ok = drag !== null && accept(drag)
  const accepted = (): DragItem | null => {
    const item = current()
    return item && accept(item) ? item : null
  }
  // A drag that ends elsewhere sends no dragleave here: reset when it ends.
  useEffect(() => {
    if (drag === null) {
      depth.current = 0
      setOver(false)
    }
  }, [drag])
  return {
    over: over && ok,
    active: ok,
    props: {
      onDragEnter: (e: DragEvent) => {
        if (!accepted()) return
        e.preventDefault()
        depth.current += 1
        setOver(true)
      },
      onDragLeave: () => {
        if (!accepted()) return
        depth.current = Math.max(0, depth.current - 1)
        if (depth.current === 0) setOver(false)
      },
      onDragOver: (e: DragEvent) => {
        if (!accepted()) return
        e.preventDefault()
        e.stopPropagation()
        e.dataTransfer.dropEffect = 'move'
      },
      onDrop: (e: DragEvent) => {
        depth.current = 0
        setOver(false)
        const item = accepted()
        if (!item) return
        e.preventDefault()
        e.stopPropagation()
        end()
        onDrop(item)
      }
    }
  }
}

export type DropTarget = ReturnType<typeof useDropTarget>
