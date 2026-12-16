// Small UI state that survives a restart, kept in localStorage.
import { useState } from 'react'
import type { View } from './board/Sidebar'

/** Like useState, but the value is saved under `key` and read back at launch. */
export function useStoredState<T extends string>(key: string, initial: T, allowed: readonly T[]): [T, (v: T) => void] {
  const [value, setValue] = useState<T>(() => {
    const saved = localStorage.getItem(key) as T | null
    return saved !== null && allowed.includes(saved) ? saved : initial
  })
  return [
    value,
    (v: T) => {
      setValue(v)
      localStorage.setItem(key, v)
    }
  ]
}

const VIEW_KEY = 'lastView'

/** Saves the page that is open for a server. */
export function saveView(profileId: string, view: View): void {
  localStorage.setItem(VIEW_KEY, JSON.stringify({ profileId, view }))
}

/** The page that was open for this server last time, if any. */
export function savedView(profileId: string): View | null {
  try {
    const s = JSON.parse(localStorage.getItem(VIEW_KEY) ?? 'null')
    if (s?.profileId !== profileId) return null
    const v = s.view
    if (v?.kind === 'node' && typeof v.node === 'string') return { kind: 'node', node: v.node }
    if (v?.kind === 'groups' || v?.kind === 'hidden' || v?.kind === 'cluster') return { kind: v.kind }
    return null
  } catch {
    return null
  }
}
