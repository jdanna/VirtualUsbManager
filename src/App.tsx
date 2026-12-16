import { useEffect, useState } from 'react'
import { getVersion } from '@tauri-apps/api/app'
import { api, toError, type Config, type Profile, type SessionInfo } from './api'
import { Sidebar, type View } from './board/Sidebar'
import { Empty, Notice, Shell } from './components'
import { DragProvider } from './drag'
import { ConnectPage } from './pages/ConnectPage'
import { Workspace } from './pages/Workspace'
import { savedView, saveView } from './stored'

export function App(): JSX.Element {
  const [config, setConfig] = useState<Config | null>(null)
  const [session, setSession] = useState<SessionInfo | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [version, setVersion] = useState('')
  const [view, setView] = useState<View>({ kind: 'servers' })
  // A profile picked in the sidebar: the connect page connects to it.
  const [request, setRequest] = useState<string | null>(null)

  useEffect(() => {
    api.loadConfig().then(setConfig, (e) => setError(toError(e).message))
    getVersion().then(setVersion, () => undefined)
  }, [])

  const foot = <div>Version {version}</div>

  if (!config) {
    return (
      <Shell foot={foot}>
        {error ? <Notice kind="error">{error}</Notice> : <Empty>Loading...</Empty>}
      </Shell>
    )
  }

  // Reopen the page that was open for this server last time.
  const connected = (s: SessionInfo): void => {
    setSession(s)
    setView(savedView(s.profileId) ?? { kind: 'node', node: '' })
  }
  const go = (v: View): void => {
    setView(v)
    if (session && v.kind !== 'servers') saveView(session.profileId, v)
  }
  const disconnect = async (): Promise<void> => {
    await api.disconnect().catch(() => undefined)
    setSession(null)
    setView({ kind: 'servers' })
  }
  const pick = (p: Profile): void => {
    setRequest(p.id)
    setView({ kind: 'servers' })
  }

  return (
    <DragProvider>
      {session ? (
        <Workspace
          key={session.profileId}
          config={config}
          setConfig={setConfig}
          session={session}
          onConnected={connected}
          onDisconnect={disconnect}
          view={view}
          setView={go}
          request={request}
          onRequest={pick}
          onRequestDone={() => setRequest(null)}
          foot={foot}
        />
      ) : (
        <Shell
          foot={foot}
          side={
            <Sidebar
              profiles={config.profiles}
              session={null}
              nodes={null}
              groupCount={0}
              view={view}
              onView={setView}
              onConnect={pick}
              onDisconnect={disconnect}
            />
          }
        >
          <ConnectPage config={config} setConfig={setConfig} onConnected={connected} request={request} onRequestDone={() => setRequest(null)} />
        </Shell>
      )}
    </DragProvider>
  )
}
