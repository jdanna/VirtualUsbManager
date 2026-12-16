import { useEffect, useRef, useState } from 'react'
import { api, newId, toError, type ApiError, type Config, type Profile, type SessionInfo } from '../api'
import { Modal, Notice, PageHeader } from '../components'

interface Props {
  config: Config
  setConfig: (c: Config) => void
  onConnected: (s: SessionInfo) => void
  /** The profile that is connected now, if any. */
  connectedId?: string | null
  /** A profile the sidebar asked to connect to. */
  request?: string | null
  onRequestDone?: () => void
}

type Prompt =
  | { kind: 'secret'; profile: Profile }
  | { kind: 'trust'; profile: Profile; error: ApiError; secret: string | null }
  | { kind: 'tfa'; profile: Profile; methods: string[] }

// Connect to the last server once per app start, if its secret is remembered.
let autoConnectTried = false

function blankProfile(): Profile {
  return { id: newId(), name: '', url: '', auth: 'token', user: 'root@pam', tokenId: '', fingerprint: null, remember: true }
}

export function ConnectPage({ config, setConfig, onConnected, connectedId, request, onRequestDone }: Props): JSX.Element {
  const [editing, setEditing] = useState<Profile | null>(null)
  const [prompt, setPrompt] = useState<Prompt | null>(null)
  const [busyId, setBusyId] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  const connect = async (profile: Profile, secret: string | null = null): Promise<void> => {
    setBusyId(profile.id)
    setError(null)
    try {
      onConnected(await api.connect(profile.id, secret))
    } catch (e) {
      const err = toError(e)
      if (err.kind === 'secretRequired') setPrompt({ kind: 'secret', profile })
      else if (err.kind === 'untrustedCert' || err.kind === 'certChanged') setPrompt({ kind: 'trust', profile, error: err, secret })
      else if (err.kind === 'tfaRequired') setPrompt({ kind: 'tfa', profile, methods: err.methods ?? [] })
      else setError(`${profile.name}: ${err.message}`)
    } finally {
      setBusyId(null)
    }
  }

  useEffect(() => {
    if (autoConnectTried) return
    autoConnectTried = true
    const last = config.profiles.find((p) => p.id === config.settings.lastProfile)
    if (last?.remember && !request) void connect(last)
  }, [])

  useEffect(() => {
    if (!request) return
    onRequestDone?.()
    const p = config.profiles.find((x) => x.id === request)
    if (p) void connect(p)
  }, [request])

  const remove = async (p: Profile): Promise<void> => {
    if (!window.confirm(`Delete the server "${p.name}" and its device groups?`)) return
    try {
      setConfig(await api.deleteProfile(p.id))
    } catch (e) {
      setError(toError(e).message)
    }
  }

  const empty = config.profiles.length === 0

  return (
    <>
      <PageHeader title="Hosts" subtitle="Connect to a Proxmox VE node or cluster.">
        {!empty && (
          <button className="btn btn-primary" onClick={() => setEditing(blankProfile())}>
            Add server
          </button>
        )}
      </PageHeader>

      {error && <Notice kind="error">{error}</Notice>}

      {empty ? (
        <div className="card signin" style={{ maxWidth: 520 }}>
          <ProfileForm
            initial={blankProfile()}
            onSaved={(cfg, p, secret) => {
              setConfig(cfg)
              void connect(p, secret)
            }}
          />
        </div>
      ) : (
        <div className="list">
          {config.profiles.map((p) => (
            <div className="row" key={p.id}>
              <div className="row-icon">
                <div className="kind-tile">PVE</div>
              </div>
              <div className="row-body">
                <div className="row-title">
                  <span>{p.name}</span>
                  {p.id === connectedId && <span className="badge badge-vm">Connected</span>}
                  {p.fingerprint && <span className="badge badge-free">Certificate pinned</span>}
                </div>
                <div className="row-desc">{p.url}</div>
                <div className="row-meta">
                  <span>{p.auth === 'token' ? `API token ${p.tokenId?.includes('!') ? p.tokenId : `${p.user}!${p.tokenId}`}` : p.user}</span>
                  {p.remember && <span>Secret in keychain</span>}
                </div>
              </div>
              <div className="row-actions">
                <button className="btn btn-ghost" onClick={() => void remove(p)}>
                  Delete
                </button>
                <button className="btn" onClick={() => setEditing(p)}>
                  Edit
                </button>
                <button className="btn btn-primary" disabled={busyId !== null || p.id === connectedId} onClick={() => void connect(p)}>
                  {busyId === p.id ? 'Connecting...' : p.id === connectedId ? 'Connected' : 'Connect'}
                </button>
              </div>
            </div>
          ))}
        </div>
      )}

      {editing && (
        <Modal title={config.profiles.some((p) => p.id === editing.id) ? 'Edit server' : 'Add server'} onClose={() => setEditing(null)}>
          <ProfileForm
            initial={editing}
            onSaved={(cfg, p, secret) => {
              setConfig(cfg)
              setEditing(null)
              void connect(p, secret)
            }}
          />
        </Modal>
      )}

      {prompt?.kind === 'secret' && (
        <SecretPrompt
          profile={prompt.profile}
          onClose={() => setPrompt(null)}
          onSubmit={(secret) => {
            setPrompt(null)
            void connect(prompt.profile, secret)
          }}
        />
      )}

      {prompt?.kind === 'trust' && (
        <TrustPrompt
          prompt={prompt}
          onClose={() => setPrompt(null)}
          onTrust={async () => {
            try {
              const cfg = await api.trustCertificate(prompt.profile.id, prompt.error.fingerprint ?? '')
              setConfig(cfg)
              setPrompt(null)
              const updated = cfg.profiles.find((p) => p.id === prompt.profile.id)
              if (updated) void connect(updated, prompt.secret)
            } catch (e) {
              setPrompt(null)
              setError(toError(e).message)
            }
          }}
        />
      )}

      {prompt?.kind === 'tfa' && (
        <TfaPrompt
          methods={prompt.methods}
          onClose={() => setPrompt(null)}
          onConnected={(s) => {
            setPrompt(null)
            onConnected(s)
          }}
        />
      )}
    </>
  )
}

function ProfileForm(props: { initial: Profile; onSaved: (c: Config, p: Profile, secret: string | null) => void }): JSX.Element {
  const [p, setP] = useState<Profile>(props.initial)
  const [secret, setSecret] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const set = (patch: Partial<Profile>): void => setP((old) => ({ ...old, ...patch }))
  const isNew = !props.initial.name

  const save = async (): Promise<void> => {
    setBusy(true)
    setError(null)
    const profile = { ...p, name: p.name.trim() || p.url.trim() }
    try {
      const cfg = await api.saveProfile(profile, secret || null)
      props.onSaved(cfg, profile, secret || null)
    } catch (e) {
      setError(toError(e).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form
      className="form-grid"
      onSubmit={(e) => {
        e.preventDefault()
        void save()
      }}
    >
      {error && <Notice kind="error">{error}</Notice>}
      <div className="field">
        <label htmlFor="url">Server address</label>
        <input id="url" className="input" autoFocus placeholder="pve.lan or https://10.0.0.5:8006" value={p.url} onChange={(e) => set({ url: e.target.value })} />
        <span className="hint">Any node of the cluster. Port 8006 is used if you do not give one.</span>
      </div>
      <div className="field">
        <label htmlFor="name">Name</label>
        <input id="name" className="input" placeholder="Home lab" value={p.name} onChange={(e) => set({ name: e.target.value })} />
      </div>
      <div className="field">
        <span className="field-label">Sign in with</span>
        <div className="segmented">
          <button type="button" className={p.auth === 'token' ? 'active' : ''} onClick={() => set({ auth: 'token' })}>
            API token
          </button>
          <button type="button" className={p.auth === 'password' ? 'active' : ''} onClick={() => set({ auth: 'password' })}>
            Password
          </button>
        </div>
        <span className="hint">
          Proxmox lets only root@pam with a password attach host and port devices. An API token can move resource mappings only.
        </span>
      </div>
      <div className="form-row">
        <div className="field">
          <label htmlFor="user">User</label>
          <input id="user" className="input" placeholder="root@pam" value={p.user} onChange={(e) => set({ user: e.target.value })} />
        </div>
        {p.auth === 'token' && (
          <div className="field">
            <label htmlFor="token">Token ID</label>
            <input id="token" className="input" placeholder="usb-manager" value={p.tokenId ?? ''} onChange={(e) => set({ tokenId: e.target.value })} />
          </div>
        )}
      </div>
      <div className="field">
        <label htmlFor="secret">{p.auth === 'token' ? 'Token secret' : 'Password'}</label>
        <input
          id="secret"
          className="input"
          type="password"
          autoComplete="off"
          placeholder={isNew ? '' : 'Leave empty to keep the stored one'}
          value={secret}
          onChange={(e) => setSecret(e.target.value)}
        />
        {p.auth === 'token' && (
          <span className="hint">Create a token in Datacenter &gt; Permissions &gt; API Tokens. See the README for the permissions it needs.</span>
        )}
      </div>
      <label className="check">
        <input type="checkbox" checked={p.remember} onChange={(e) => set({ remember: e.target.checked })} />
        Remember the {p.auth === 'token' ? 'secret' : 'password'} in the system keychain
      </label>
      <div className="page-actions" style={{ justifyContent: 'flex-end' }}>
        <button className="btn btn-primary" type="submit" disabled={busy || !p.url.trim()}>
          {busy ? 'Saving...' : 'Save and connect'}
        </button>
      </div>
    </form>
  )
}

function SecretPrompt(props: { profile: Profile; onClose: () => void; onSubmit: (s: string) => void }): JSX.Element {
  const [secret, setSecret] = useState('')
  const what = props.profile.auth === 'token' ? 'token secret' : 'password'
  return (
    <Modal
      narrow
      title={`Connect to ${props.profile.name}`}
      onClose={props.onClose}
      footer={
        <button className="btn btn-primary" form="secret-form" type="submit" disabled={!secret}>
          Connect
        </button>
      }
    >
      <form
        id="secret-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault()
          if (secret) props.onSubmit(secret)
        }}
      >
        <div className="field">
          <label htmlFor="prompt-secret">Enter the {what} for {props.profile.user}</label>
          <input id="prompt-secret" className="input" type="password" autoFocus value={secret} onChange={(e) => setSecret(e.target.value)} />
        </div>
      </form>
    </Modal>
  )
}

function TrustPrompt(props: { prompt: Extract<Prompt, { kind: 'trust' }>; onClose: () => void; onTrust: () => void }): JSX.Element {
  const { error, profile } = props.prompt
  const changed = error.kind === 'certChanged'
  return (
    <Modal
      narrow
      title={changed ? 'Certificate changed' : 'Trust this certificate?'}
      onClose={props.onClose}
      footer={
        <>
          <button className="btn" onClick={props.onClose}>
            Cancel
          </button>
          <button className={changed ? 'btn btn-danger' : 'btn btn-primary'} onClick={props.onTrust}>
            {changed ? 'Trust the new certificate' : 'Trust and connect'}
          </button>
        </>
      }
    >
      <div className="form-grid">
        {changed ? (
          <Notice kind="error">{error.message}</Notice>
        ) : (
          <p className="hint">
            {profile.url} uses a certificate that no public authority signed. A new Proxmox install does this. Compare the
            fingerprint below with the one in the Proxmox web UI (Node &gt; System &gt; Certificates) before you trust it.
          </p>
        )}
        <div className="field">
          <span className="field-label">SHA-256 fingerprint{changed ? ' (new)' : ''}</span>
          <div className="fingerprint">{error.fingerprint}</div>
        </div>
        {changed && (
          <div className="field">
            <span className="field-label">Trusted fingerprint (old)</span>
            <div className="fingerprint">{error.expected}</div>
          </div>
        )}
      </div>
    </Modal>
  )
}

function TfaPrompt(props: { methods: string[]; onClose: () => void; onConnected: (s: SessionInfo) => void }): JSX.Element {
  const [code, setCode] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const input = useRef<HTMLInputElement>(null)
  const supported = props.methods.some((m) => ['totp', 'recovery', 'yubico'].includes(m))

  const submit = async (): Promise<void> => {
    setBusy(true)
    setError(null)
    try {
      props.onConnected(await api.submitTfa(code))
    } catch (e) {
      setError(toError(e).message)
      setCode('')
      input.current?.focus()
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal
      narrow
      title="Two-factor authentication"
      onClose={props.onClose}
      footer={
        <button className="btn btn-primary" form="tfa-form" type="submit" disabled={busy || !code.trim()}>
          {busy ? 'Checking...' : 'Continue'}
        </button>
      }
    >
      <form
        id="tfa-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault()
          void submit()
        }}
      >
        {error && <Notice kind="error">{error}</Notice>}
        {!supported && (
          <Notice>This account has only WebAuthn or U2F, which this app cannot use. Sign in with an API token instead.</Notice>
        )}
        <div className="field">
          <label htmlFor="tfa">Code from your authenticator app, or a recovery key</label>
          <input id="tfa" ref={input} className="input" autoFocus autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} />
        </div>
      </form>
    </Modal>
  )
}
