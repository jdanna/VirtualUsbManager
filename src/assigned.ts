// Which VM each group was last moved to, so a VM can show a group whose
// devices did not all arrive. Kept per server in localStorage.
import { useCallback, useState } from 'react'

const key = (profileId: string): string => `assigned:${profileId}`

function load(profileId: string): Record<string, string> {
  try {
    const v = JSON.parse(localStorage.getItem(key(profileId)) ?? '{}')
    return v && typeof v === 'object' ? v : {}
  } catch {
    return {}
  }
}

export function useAssignments(profileId: string) {
  const [map, setMap] = useState<Record<string, string>>(() => load(profileId))
  const set = useCallback(
    (groupId: string, vm: { node: string; vmid: number } | null) => {
      setMap((prev) => {
        const next = { ...prev }
        if (vm) next[groupId] = `${vm.node}/${vm.vmid}`
        else delete next[groupId]
        localStorage.setItem(key(profileId), JSON.stringify(next))
        return next
      })
    },
    [profileId]
  )
  return {
    /** True if the group was last moved to this VM. */
    on: (groupId: string, vm: { node: string; vmid: number }): boolean => map[groupId] === `${vm.node}/${vm.vmid}`,
    set
  }
}

export type Assignments = ReturnType<typeof useAssignments>
