import { useEffect, type ReactNode } from 'react'
import icon from './assets/icon.svg'

export function PageHeader(props: { title: string; subtitle?: ReactNode; children?: ReactNode }): JSX.Element {
  return (
    <header className="page-header">
      <div>
        <h1>{props.title}</h1>
        {props.subtitle && <p>{props.subtitle}</p>}
      </div>
      <div className="page-actions">{props.children}</div>
    </header>
  )
}

export function Notice({ kind = 'warn', children }: { kind?: 'warn' | 'error' | 'info'; children: ReactNode }): JSX.Element {
  return <div className={`notice notice-${kind}`}>{children}</div>
}

export function Modal(props: {
  title: string
  onClose: () => void
  children: ReactNode
  footer?: ReactNode
  narrow?: boolean
}): JSX.Element {
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') props.onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [props.onClose])

  return (
    <div className="modal-backdrop" onMouseDown={props.onClose}>
      <div
        className={props.narrow ? 'modal modal-narrow' : 'modal'}
        role="dialog"
        aria-label={props.title}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="modal-head">
          <h2>{props.title}</h2>
          <button className="btn btn-ghost" onClick={props.onClose}>
            Close
          </button>
        </div>
        <div className="modal-body">{props.children}</div>
        {props.footer && <div className="modal-foot">{props.footer}</div>}
      </div>
    </div>
  )
}

export function Empty({ children }: { children: ReactNode }): JSX.Element {
  return <div className="empty">{children}</div>
}

/** The sidebar and content layout that every page uses. */
export function Shell(props: { side?: ReactNode; foot?: ReactNode; children: ReactNode }): JSX.Element {
  return (
    <div className="shell">
      <nav className="sidebar">
        <div className="brand">
          <img src={icon} alt="" />
          <div>
            <div className="brand-name">USB Manager</div>
            <div className="brand-sub">for Proxmox VE</div>
          </div>
        </div>
        {props.side}
        <div className="sidebar-foot">{props.foot}</div>
      </nav>
      <main className="content">{props.children}</main>
    </div>
  )
}
